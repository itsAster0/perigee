//! Sandboxed app-owned file store contract shared across plugins (`@perigee/files`,
//! `@perigee/http` downloads, `@perigee/system` open/share, and native views).
//!
//! Scripts only ever see opaque file IDs and sanitized display names — raw filesystem paths never
//! cross into Luau. Host apps supply either [`LocalFileStore`] (persistent, atomic index + blob
//! storage under an app-private directory) or [`MemoryFileStore`] (for deterministic headless tests).

use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::CancelFlag;

/// Metadata for one stored app-owned file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileInfo {
    /// Opaque stable identifier (never a raw filesystem path).
    pub id: String,
    /// Logical folder name (e.g. `"docs"`, `"downloads"`).
    pub folder: String,
    /// Sanitized display file name (e.g. `"Report.pdf"`).
    pub name: String,
    /// Exact byte length of the stored file.
    pub size_bytes: u64,
    /// MIME type (e.g. `"application/pdf"`).
    pub mime_type: String,
    /// Last-modified Unix timestamp in milliseconds.
    pub modified_ms: i64,
}

/// Host-side resolution of an opaque file ID for native actions (`open_file`, `share`, `export`,
/// PDF preview). Never exposed directly to Luau.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedFile {
    pub info: FileInfo,
    /// Local filesystem path when backed by a persistent disk store, or `None` for in-memory stores.
    pub path: Option<PathBuf>,
}

/// Configurable capacity limits enforced by [`FileStore`] implementations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStoreLimits {
    /// Maximum size in bytes of a single stored file (default: 64 MiB).
    pub max_file_bytes: u64,
    /// Maximum aggregate bytes across all stored files (default: 256 MiB).
    pub max_total_bytes: u64,
    /// Maximum number of stored files (default: 4096).
    pub max_files: usize,
    /// Default/hard ceiling when reading file bytes back into Luau (default: 4 MiB).
    pub max_read_bytes: usize,
}

impl Default for FileStoreLimits {
    fn default() -> Self {
        Self {
            max_file_bytes: 64 * 1024 * 1024,
            max_total_bytes: 256 * 1024 * 1024,
            max_files: 4096,
            max_read_bytes: 4 * 1024 * 1024,
        }
    }
}

/// Errors produced by [`FileStore`] and [`FileExporter`] implementations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileStoreError {
    InvalidArgument(String),
    NotFound(String),
    LimitExceeded(String),
    Unavailable(String),
    Io(String),
}

impl fmt::Display for FileStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidArgument(msg) => write!(f, "invalid file store argument: {msg}"),
            Self::NotFound(msg) => write!(f, "file not found: {msg}"),
            Self::LimitExceeded(msg) => write!(f, "file store limit exceeded: {msg}"),
            Self::Unavailable(msg) => write!(f, "file store unavailable: {msg}"),
            Self::Io(msg) => write!(f, "file store I/O error: {msg}"),
        }
    }
}

impl std::error::Error for FileStoreError {}

/// Streaming write handle returned by [`FileStore::begin_write`].
///
/// Dropping without calling [`Self::commit`] discards any partially written bytes cleanly.
pub trait FileWriteSink: Send {
    /// Appends a chunk of bytes, enforcing configured file and store size ceilings.
    fn write_chunk(&mut self, bytes: &[u8]) -> Result<(), FileStoreError>;

    /// Updates the display file name and/or MIME type before commit (e.g. after HTTP
    /// `Content-Disposition` / `Content-Type` headers arrive).
    fn set_metadata(
        &mut self,
        name: Option<&str>,
        mime_type: Option<&str>,
    ) -> Result<(), FileStoreError>;

    /// Atomically publishes the written file and returns its [`FileInfo`].
    fn commit(self: Box<Self>) -> Result<FileInfo, FileStoreError>;

    /// Aborts the write and cleans up any temporary bytes.
    fn abort(self: Box<Self>);
}

/// Pluggable app-owned sandboxed file store.
pub trait FileStore: Send + Sync {
    fn limits(&self) -> FileStoreLimits;

    fn begin_write(
        &self,
        folder: &str,
        name: &str,
        mime_type: &str,
    ) -> Result<Box<dyn FileWriteSink>, FileStoreError>;

    fn write_bytes(
        &self,
        folder: &str,
        name: &str,
        mime_type: &str,
        data: &[u8],
    ) -> Result<FileInfo, FileStoreError> {
        let mut sink = self.begin_write(folder, name, mime_type)?;
        if let Err(err) = sink.write_chunk(data) {
            sink.abort();
            return Err(err);
        }
        sink.commit()
    }

    fn list(&self, folder: Option<&str>) -> Result<Vec<FileInfo>, FileStoreError>;

    fn info(&self, id: &str) -> Result<Option<FileInfo>, FileStoreError>;

    fn read_bytes(&self, id: &str, max_bytes: usize) -> Result<Vec<u8>, FileStoreError>;

    /// Reads a byte slice starting at `offset` up to `length` bytes (clamped to `limits().max_read_bytes`)
    /// without failing just because the full file exceeds `max_read_bytes`.
    fn read_range(&self, id: &str, offset: u64, length: usize) -> Result<Vec<u8>, FileStoreError> {
        let cap = length.min(self.limits().max_read_bytes);
        if cap == 0 {
            let _ = self
                .info(id)?
                .ok_or_else(|| FileStoreError::NotFound("file id not found".to_owned()))?;
            return Ok(Vec::new());
        }
        let all = self.read_bytes(id, self.limits().max_read_bytes)?;
        let start = usize::try_from(offset).unwrap_or(all.len()).min(all.len());
        let end = start.saturating_add(cap).min(all.len());
        Ok(all[start..end].to_vec())
    }

    fn rename(&self, id: &str, new_name: &str) -> Result<bool, FileStoreError>;

    fn delete(&self, id: &str) -> Result<bool, FileStoreError>;

    fn resolve(&self, id: &str) -> Result<Option<ResolvedFile>, FileStoreError>;
}

/// Optional pluggable exporter for saving an app-owned file to user-visible OS storage
/// (e.g. Android `MediaStore.Downloads` or iOS Files).
pub trait FileExporter: Send + Sync {
    fn export_file(
        &self,
        file: &ResolvedFile,
        bytes: &[u8],
        cancel: &CancelFlag,
    ) -> Result<bool, FileStoreError>;
}

/// Validates and normalizes a sandboxed folder name (e.g. `"docs"`, `"downloads/2026"`).
pub fn validate_folder(folder: &str) -> Result<String, FileStoreError> {
    let trimmed = folder.trim();
    if trimmed.is_empty() {
        return Ok("default".to_owned());
    }
    if trimmed.len() > 64 {
        return Err(FileStoreError::InvalidArgument(
            "folder name exceeds 64 characters".to_owned(),
        ));
    }
    if trimmed.starts_with('/') || trimmed.ends_with('/') || trimmed.contains('\\') {
        return Err(FileStoreError::InvalidArgument(
            "folder must be a relative slash-separated name".to_owned(),
        ));
    }
    let mut parts = Vec::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err(FileStoreError::InvalidArgument(
                "folder contains empty or traversal segment".to_owned(),
            ));
        }
        if !seg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return Err(FileStoreError::InvalidArgument(
                "folder segments may only contain ASCII letters, digits, '.', '-', and '_'"
                    .to_owned(),
            ));
        }
        parts.push(seg);
    }
    Ok(parts.join("/"))
}

/// Sanitizes a user or server-supplied display file name, stripping path separators and control
/// characters.
pub fn sanitize_file_name(name: &str) -> Result<String, FileStoreError> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("").trim();
    if base.is_empty() || base == "." || base == ".." {
        return Err(FileStoreError::InvalidArgument(
            "file name cannot be empty or traversal".to_owned(),
        ));
    }
    let cleaned: String = base
        .chars()
        .filter(|c| !c.is_control() && *c != '/' && *c != '\\' && *c != '\0')
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return Err(FileStoreError::InvalidArgument(
            "file name is invalid after sanitization".to_owned(),
        ));
    }
    if trimmed.len() > 180 {
        return Err(FileStoreError::InvalidArgument(
            "file name exceeds 180 bytes".to_owned(),
        ));
    }
    Ok(trimmed.to_owned())
}

/// Validates an opaque file ID (safe ASCII token only, never a path).
pub fn validate_file_id(id: &str) -> Result<&str, FileStoreError> {
    if id.is_empty()
        || id.len() > 96
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(FileStoreError::InvalidArgument(
            "invalid opaque file id".to_owned(),
        ));
    }
    Ok(id)
}

/// Infers a standard MIME type from a file name extension, falling back to
/// `"application/octet-stream"`.
pub fn infer_mime_type(name: &str) -> &'static str {
    let ext = name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase());
    match ext.as_deref() {
        Some("pdf") => "application/pdf",
        Some("txt") => "text/plain; charset=utf-8",
        Some("csv") => "text/csv; charset=utf-8",
        Some("tsv") => "text/tab-separated-values; charset=utf-8",
        Some("json") => "application/json",
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("xml") => "application/xml",
        Some("md") => "text/markdown; charset=utf-8",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("svg") => "image/svg+xml",
        Some("zip") => "application/zip",
        Some("gz") => "application/gzip",
        Some("xlsx") => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        Some("docx") => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        Some("pptx") => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        Some("mp3") => "audio/mpeg",
        Some("wav") => "audio/wav",
        Some("mp4") => "video/mp4",
        _ => "application/octet-stream",
    }
}

#[allow(clippy::disallowed_methods)]
fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

static ID_SEQ: AtomicU64 = AtomicU64::new(1);

fn next_file_id() -> String {
    let seq = ID_SEQ.fetch_add(1, Ordering::Relaxed);
    let ts = now_unix_ms().max(0) as u64;
    format!("f_{ts:012x}_{seq:06x}")
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn sort_infos(items: &mut [FileInfo]) {
    items.sort_by(|a, b| {
        b.modified_ms
            .cmp(&a.modified_ms)
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.id.cmp(&b.id))
    });
}

// --- In-memory FileStore (headless tests & previews) ---

#[derive(Clone)]
struct MemoryEntry {
    info: FileInfo,
    bytes: Vec<u8>,
}

/// In-memory [`FileStore`] for deterministic headless tests and previews.
pub struct MemoryFileStore {
    limits: FileStoreLimits,
    entries: std::sync::Arc<Mutex<BTreeMap<String, MemoryEntry>>>,
}

impl Default for MemoryFileStore {
    fn default() -> Self {
        Self::with_limits(FileStoreLimits::default())
    }
}

impl MemoryFileStore {
    pub fn with_limits(limits: FileStoreLimits) -> Self {
        Self {
            limits,
            entries: std::sync::Arc::new(Mutex::new(BTreeMap::new())),
        }
    }
}

struct MemoryWriteSink {
    limits: FileStoreLimits,
    entries: std::sync::Arc<Mutex<BTreeMap<String, MemoryEntry>>>,
    id: String,
    folder: String,
    name: String,
    mime_type: String,
    buf: Vec<u8>,
}

impl FileWriteSink for MemoryWriteSink {
    fn write_chunk(&mut self, bytes: &[u8]) -> Result<(), FileStoreError> {
        let next = (self.buf.len() as u64).saturating_add(bytes.len() as u64);
        if next > self.limits.max_file_bytes {
            return Err(FileStoreError::LimitExceeded(
                "file exceeds max_file_bytes".to_owned(),
            ));
        }
        self.buf.extend_from_slice(bytes);
        Ok(())
    }

    fn set_metadata(
        &mut self,
        name: Option<&str>,
        mime_type: Option<&str>,
    ) -> Result<(), FileStoreError> {
        if let Some(n) = name {
            self.name = sanitize_file_name(n)?;
        }
        if let Some(m) = mime_type {
            let trimmed = m.trim();
            if !trimmed.is_empty() {
                self.mime_type = trimmed.to_owned();
            }
        }
        Ok(())
    }

    fn commit(self: Box<Self>) -> Result<FileInfo, FileStoreError> {
        let mut map = lock(&self.entries);
        if map.len() >= self.limits.max_files {
            return Err(FileStoreError::LimitExceeded(
                "file store reached max_files".to_owned(),
            ));
        }
        let existing_bytes: u64 = map.values().map(|e| e.info.size_bytes).sum();
        let size_bytes = self.buf.len() as u64;
        if existing_bytes.saturating_add(size_bytes) > self.limits.max_total_bytes {
            return Err(FileStoreError::LimitExceeded(
                "file store exceeds max_total_bytes".to_owned(),
            ));
        }
        let info = FileInfo {
            id: self.id.clone(),
            folder: self.folder,
            name: self.name,
            size_bytes,
            mime_type: self.mime_type,
            modified_ms: now_unix_ms(),
        };
        map.insert(
            self.id,
            MemoryEntry {
                info: info.clone(),
                bytes: self.buf,
            },
        );
        Ok(info)
    }

    fn abort(self: Box<Self>) {}
}

impl FileStore for MemoryFileStore {
    fn limits(&self) -> FileStoreLimits {
        self.limits
    }

    fn begin_write(
        &self,
        folder: &str,
        name: &str,
        mime_type: &str,
    ) -> Result<Box<dyn FileWriteSink>, FileStoreError> {
        let folder = validate_folder(folder)?;
        let name = sanitize_file_name(name)?;
        let mime = if mime_type.trim().is_empty() {
            infer_mime_type(&name).to_owned()
        } else {
            mime_type.trim().to_owned()
        };
        Ok(Box::new(MemoryWriteSink {
            limits: self.limits,
            entries: std::sync::Arc::clone(&self.entries),
            id: next_file_id(),
            folder,
            name,
            mime_type: mime,
            buf: Vec::new(),
        }))
    }

    fn list(&self, folder: Option<&str>) -> Result<Vec<FileInfo>, FileStoreError> {
        let filter = match folder {
            Some(f) => Some(validate_folder(f)?),
            None => None,
        };
        let map = lock(&self.entries);
        let mut items: Vec<FileInfo> = map
            .values()
            .filter(|e| filter.as_deref().is_none_or(|f| e.info.folder == f))
            .map(|e| e.info.clone())
            .collect();
        sort_infos(&mut items);
        Ok(items)
    }

    fn info(&self, id: &str) -> Result<Option<FileInfo>, FileStoreError> {
        let id = validate_file_id(id)?;
        Ok(lock(&self.entries).get(id).map(|e| e.info.clone()))
    }

    fn read_bytes(&self, id: &str, max_bytes: usize) -> Result<Vec<u8>, FileStoreError> {
        let id = validate_file_id(id)?;
        let cap = max_bytes.min(self.limits.max_read_bytes);
        let map = lock(&self.entries);
        let entry = map
            .get(id)
            .ok_or_else(|| FileStoreError::NotFound("file id not found".to_owned()))?;
        if entry.bytes.len() > cap {
            return Err(FileStoreError::LimitExceeded(
                "file exceeds max_bytes read limit".to_owned(),
            ));
        }
        Ok(entry.bytes.clone())
    }

    fn read_range(&self, id: &str, offset: u64, length: usize) -> Result<Vec<u8>, FileStoreError> {
        let id = validate_file_id(id)?;
        let cap = length.min(self.limits.max_read_bytes);
        let map = lock(&self.entries);
        let entry = map
            .get(id)
            .ok_or_else(|| FileStoreError::NotFound("file id not found".to_owned()))?;
        let start = usize::try_from(offset)
            .unwrap_or(entry.bytes.len())
            .min(entry.bytes.len());
        let end = start.saturating_add(cap).min(entry.bytes.len());
        Ok(entry.bytes[start..end].to_vec())
    }

    fn rename(&self, id: &str, new_name: &str) -> Result<bool, FileStoreError> {
        let id = validate_file_id(id)?;
        let clean = sanitize_file_name(new_name)?;
        let mut map = lock(&self.entries);
        let Some(entry) = map.get_mut(id) else {
            return Ok(false);
        };
        entry.info.name = clean;
        entry.info.modified_ms = now_unix_ms();
        Ok(true)
    }

    fn delete(&self, id: &str) -> Result<bool, FileStoreError> {
        let id = validate_file_id(id)?;
        Ok(lock(&self.entries).remove(id).is_some())
    }

    fn resolve(&self, id: &str) -> Result<Option<ResolvedFile>, FileStoreError> {
        let id = validate_file_id(id)?;
        Ok(lock(&self.entries).get(id).map(|e| ResolvedFile {
            info: e.info.clone(),
            path: None,
        }))
    }
}

// --- Persistent disk-backed LocalFileStore ---

#[derive(Default)]
struct LocalIndex {
    entries: BTreeMap<String, FileInfo>,
}

impl LocalIndex {
    /// Saves the index with `info` in it, or without `id`. If that fails, nothing changes.
    fn put(&mut self, root: &Path, id: &str, info: Option<FileInfo>) -> Result<(), FileStoreError> {
        let before = match info {
            Some(info) => self.entries.insert(id.to_owned(), info),
            None => self.entries.remove(id),
        };
        save_index(root, &self.entries).inspect_err(|_| {
            match before {
                Some(before) => self.entries.insert(id.to_owned(), before),
                None => self.entries.remove(id),
            };
        })
    }
}

type SharedIndex = std::sync::Arc<Mutex<LocalIndex>>;

/// The index of each open directory. Two stores with an index of their own would overwrite each
/// other's.
static OPEN_INDEXES: Mutex<BTreeMap<PathBuf, std::sync::Weak<Mutex<LocalIndex>>>> =
    Mutex::new(BTreeMap::new());

fn open_index(root: &Path) -> Result<SharedIndex, FileStoreError> {
    let key = fs::canonicalize(root)
        .map_err(|e| FileStoreError::Io(format!("resolve store dir: {e}")))?;
    let mut open = lock(&OPEN_INDEXES);
    open.retain(|_, index| index.strong_count() > 0);
    if let Some(index) = open.get(&key).and_then(std::sync::Weak::upgrade) {
        return Ok(index);
    }
    let entries = load_index(root)?;
    let index = std::sync::Arc::new(Mutex::new(LocalIndex { entries }));
    open.insert(key, std::sync::Arc::downgrade(&index));
    Ok(index)
}

/// Persistent app-private [`FileStore`] backed by a local directory with atomic temp-file writes
/// and an atomic metadata index that survives app restarts.
///
/// Stores of the same directory share their files within a process. Two processes must not open
/// the same directory.
pub struct LocalFileStore {
    root: PathBuf,
    limits: FileStoreLimits,
    state: SharedIndex,
}

impl LocalFileStore {
    /// Opens or creates a persistent file store rooted at `root`.
    pub fn open(root: impl Into<PathBuf>, limits: FileStoreLimits) -> Result<Self, FileStoreError> {
        let root = root.into();
        let blobs_dir = root.join("blobs");
        fs::create_dir_all(&blobs_dir)
            .map_err(|e| FileStoreError::Io(format!("create store dir: {e}")))?;
        let state = open_index(&root)?;
        Ok(Self {
            root,
            limits,
            state,
        })
    }

    /// Convenience constructor using default [`FileStoreLimits`].
    pub fn new(root: impl Into<PathBuf>) -> Result<Self, FileStoreError> {
        Self::open(root, FileStoreLimits::default())
    }

    fn blob_path(root: &Path, id: &str, name: &str) -> PathBuf {
        // Preserve safe ASCII extension on disk so OS viewers (Android FileProvider / iOS
        // UIDocumentInteractionController / PDFKit) detect file types accurately.
        let ext = name.rsplit_once('.').map(|(_, e)| e).filter(|e| {
            !e.is_empty() && e.len() <= 12 && e.bytes().all(|b| b.is_ascii_alphanumeric())
        });
        let file_name = match ext {
            Some(ext) => format!("{id}.{ext}"),
            None => id.to_owned(),
        };
        root.join("blobs").join(file_name)
    }
}

struct LocalWriteSink {
    root: PathBuf,
    limits: FileStoreLimits,
    state: SharedIndex,
    id: String,
    folder: String,
    name: String,
    mime_type: String,
    tmp_path: PathBuf,
    file: Option<File>,
    written: u64,
}

impl Drop for LocalWriteSink {
    fn drop(&mut self) {
        if self.file.take().is_some() {
            let _ = fs::remove_file(&self.tmp_path);
        }
    }
}

impl FileWriteSink for LocalWriteSink {
    fn write_chunk(&mut self, bytes: &[u8]) -> Result<(), FileStoreError> {
        let next = self.written.saturating_add(bytes.len() as u64);
        if next > self.limits.max_file_bytes {
            return Err(FileStoreError::LimitExceeded(
                "file exceeds max_file_bytes".to_owned(),
            ));
        }
        let file = self
            .file
            .as_mut()
            .ok_or_else(|| FileStoreError::Io("write sink already closed".to_owned()))?;
        file.write_all(bytes)
            .map_err(|e| FileStoreError::Io(format!("write chunk: {e}")))?;
        self.written = next;
        Ok(())
    }

    fn set_metadata(
        &mut self,
        name: Option<&str>,
        mime_type: Option<&str>,
    ) -> Result<(), FileStoreError> {
        if let Some(n) = name {
            self.name = sanitize_file_name(n)?;
        }
        if let Some(m) = mime_type {
            let trimmed = m.trim();
            if !trimmed.is_empty() {
                self.mime_type = trimmed.to_owned();
            }
        }
        Ok(())
    }

    fn commit(mut self: Box<Self>) -> Result<FileInfo, FileStoreError> {
        if let Some(mut f) = self.file.take() {
            f.flush()
                .map_err(|e| FileStoreError::Io(format!("flush temp file: {e}")))?;
        } else {
            return Err(FileStoreError::Io("write sink already closed".to_owned()));
        }

        let mut guard = lock(&self.state);
        if guard.entries.len() >= self.limits.max_files {
            let _ = fs::remove_file(&self.tmp_path);
            return Err(FileStoreError::LimitExceeded(
                "file store reached max_files".to_owned(),
            ));
        }
        let existing_bytes: u64 = guard.entries.values().map(|e| e.size_bytes).sum();
        if existing_bytes.saturating_add(self.written) > self.limits.max_total_bytes {
            let _ = fs::remove_file(&self.tmp_path);
            return Err(FileStoreError::LimitExceeded(
                "file store exceeds max_total_bytes".to_owned(),
            ));
        }

        let final_path = LocalFileStore::blob_path(&self.root, &self.id, &self.name);
        fs::rename(&self.tmp_path, &final_path).map_err(|e| {
            let _ = fs::remove_file(&self.tmp_path);
            FileStoreError::Io(format!("commit file: {e}"))
        })?;

        let info = FileInfo {
            id: self.id.clone(),
            folder: self.folder.clone(),
            name: self.name.clone(),
            size_bytes: self.written,
            mime_type: self.mime_type.clone(),
            modified_ms: now_unix_ms(),
        };
        (guard.put(&self.root, &self.id, Some(info.clone()))).inspect_err(|_| {
            let _ = fs::remove_file(&final_path);
        })?;
        Ok(info)
    }

    fn abort(mut self: Box<Self>) {
        self.file.take();
        let _ = fs::remove_file(&self.tmp_path);
    }
}

impl FileStore for LocalFileStore {
    fn limits(&self) -> FileStoreLimits {
        self.limits
    }

    fn begin_write(
        &self,
        folder: &str,
        name: &str,
        mime_type: &str,
    ) -> Result<Box<dyn FileWriteSink>, FileStoreError> {
        let folder = validate_folder(folder)?;
        let name = sanitize_file_name(name)?;
        let mime = if mime_type.trim().is_empty() {
            infer_mime_type(&name).to_owned()
        } else {
            mime_type.trim().to_owned()
        };
        let id = next_file_id();
        let tmp_path = self.root.join(format!(".tmp_{id}"));
        let file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&tmp_path)
            .map_err(|e| FileStoreError::Io(format!("create temp file: {e}")))?;
        Ok(Box::new(LocalWriteSink {
            root: self.root.clone(),
            limits: self.limits,
            state: std::sync::Arc::clone(&self.state),
            id,
            folder,
            name,
            mime_type: mime,
            tmp_path,
            file: Some(file),
            written: 0,
        }))
    }

    fn list(&self, folder: Option<&str>) -> Result<Vec<FileInfo>, FileStoreError> {
        let filter = match folder {
            Some(f) => Some(validate_folder(f)?),
            None => None,
        };
        let guard = lock(&self.state);
        let mut items: Vec<FileInfo> = guard
            .entries
            .values()
            .filter(|e| filter.as_deref().is_none_or(|f| e.folder == f))
            .cloned()
            .collect();
        sort_infos(&mut items);
        Ok(items)
    }

    fn info(&self, id: &str) -> Result<Option<FileInfo>, FileStoreError> {
        let id = validate_file_id(id)?;
        Ok(lock(&self.state).entries.get(id).cloned())
    }

    fn read_bytes(&self, id: &str, max_bytes: usize) -> Result<Vec<u8>, FileStoreError> {
        let id = validate_file_id(id)?;
        let cap = max_bytes.min(self.limits.max_read_bytes);
        let path = {
            let guard = lock(&self.state);
            let info = guard
                .entries
                .get(id)
                .ok_or_else(|| FileStoreError::NotFound("file id not found".to_owned()))?;
            if info.size_bytes > cap as u64 {
                return Err(FileStoreError::LimitExceeded(
                    "file exceeds max_bytes read limit".to_owned(),
                ));
            }
            Self::blob_path(&self.root, &info.id, &info.name)
        };
        let f =
            File::open(&path).map_err(|e| FileStoreError::Io(format!("open stored file: {e}")))?;
        let mut out = Vec::new();
        f.take((cap as u64).saturating_add(1))
            .read_to_end(&mut out)
            .map_err(|e| FileStoreError::Io(format!("read stored file: {e}")))?;
        if out.len() > cap {
            return Err(FileStoreError::LimitExceeded(
                "file exceeds max_bytes read limit".to_owned(),
            ));
        }
        Ok(out)
    }

    fn read_range(&self, id: &str, offset: u64, length: usize) -> Result<Vec<u8>, FileStoreError> {
        let id = validate_file_id(id)?;
        let cap = length.min(self.limits.max_read_bytes);
        let (path, size) = {
            let guard = lock(&self.state);
            let info = guard
                .entries
                .get(id)
                .ok_or_else(|| FileStoreError::NotFound("file id not found".to_owned()))?;
            (
                Self::blob_path(&self.root, &info.id, &info.name),
                info.size_bytes,
            )
        };
        if cap == 0 || offset >= size {
            return Ok(Vec::new());
        }
        let mut f =
            File::open(&path).map_err(|e| FileStoreError::Io(format!("open stored file: {e}")))?;
        f.seek(SeekFrom::Start(offset))
            .map_err(|e| FileStoreError::Io(format!("seek stored file: {e}")))?;
        let mut out = Vec::with_capacity(cap.min(64 * 1024));
        f.take(cap as u64)
            .read_to_end(&mut out)
            .map_err(|e| FileStoreError::Io(format!("read stored file range: {e}")))?;
        Ok(out)
    }

    fn rename(&self, id: &str, new_name: &str) -> Result<bool, FileStoreError> {
        let id = validate_file_id(id)?;
        let clean = sanitize_file_name(new_name)?;
        let mut guard = lock(&self.state);
        let Some(existing) = guard.entries.get(id).cloned() else {
            return Ok(false);
        };
        let old_path = Self::blob_path(&self.root, &existing.id, &existing.name);
        let new_path = Self::blob_path(&self.root, &existing.id, &clean);
        let moves = old_path != new_path && old_path.exists();
        if moves {
            fs::rename(&old_path, &new_path)
                .map_err(|e| FileStoreError::Io(format!("rename stored file: {e}")))?;
        }
        let renamed = FileInfo {
            name: clean,
            modified_ms: now_unix_ms(),
            ..existing
        };
        guard.put(&self.root, id, Some(renamed)).inspect_err(|_| {
            if moves {
                let _ = fs::rename(&new_path, &old_path);
            }
        })?;
        Ok(true)
    }

    fn delete(&self, id: &str) -> Result<bool, FileStoreError> {
        let id = validate_file_id(id)?;
        let mut guard = lock(&self.state);
        let Some(info) = guard.entries.get(id) else {
            return Ok(false);
        };
        let path = Self::blob_path(&self.root, &info.id, &info.name);
        guard.put(&self.root, id, None)?;
        let _ = fs::remove_file(&path);
        Ok(true)
    }

    fn resolve(&self, id: &str) -> Result<Option<ResolvedFile>, FileStoreError> {
        let id = validate_file_id(id)?;
        let guard = lock(&self.state);
        Ok(guard.entries.get(id).map(|info| ResolvedFile {
            path: Some(Self::blob_path(&self.root, &info.id, &info.name)),
            info: info.clone(),
        }))
    }
}

const INDEX_FILE: &str = "index.v1";
const INDEX_TMP_FILE: &str = ".index.v1.tmp";

fn escape_index_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '%' => out.push_str("%25"),
            '\t' => out.push_str("%09"),
            '\n' => out.push_str("%0A"),
            '\r' => out.push_str("%0D"),
            _ => out.push(c),
        }
    }
    out
}

fn unescape_index_field(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hi = (bytes[i + 1] as char).to_digit(16)?;
            let lo = (bytes[i + 2] as char).to_digit(16)?;
            out.push(((hi << 4) | lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn save_index(root: &Path, entries: &BTreeMap<String, FileInfo>) -> Result<(), FileStoreError> {
    let mut text = String::new();
    for info in entries.values() {
        text.push_str(&info.id);
        text.push('\t');
        text.push_str(&escape_index_field(&info.folder));
        text.push('\t');
        text.push_str(&escape_index_field(&info.name));
        text.push('\t');
        text.push_str(&info.size_bytes.to_string());
        text.push('\t');
        text.push_str(&escape_index_field(&info.mime_type));
        text.push('\t');
        text.push_str(&info.modified_ms.to_string());
        text.push('\n');
    }
    let tmp = root.join(INDEX_TMP_FILE);
    let final_path = root.join(INDEX_FILE);
    fs::write(&tmp, text.as_bytes())
        .map_err(|e| FileStoreError::Io(format!("write index temp: {e}")))?;
    fs::rename(&tmp, &final_path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        FileStoreError::Io(format!("commit index: {e}"))
    })?;
    Ok(())
}

fn load_index(root: &Path) -> Result<BTreeMap<String, FileInfo>, FileStoreError> {
    let path = root.join(INDEX_FILE);
    if !path.exists() {
        return Ok(BTreeMap::new());
    }
    let raw =
        fs::read_to_string(&path).map_err(|e| FileStoreError::Io(format!("read index: {e}")))?;
    let mut out = BTreeMap::new();
    for line in raw.lines() {
        if line.is_empty() {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() != 6 {
            continue;
        }
        let Ok(id) = validate_file_id(cols[0]) else {
            continue;
        };
        let Some(folder) = unescape_index_field(cols[1]) else {
            continue;
        };
        let Some(name) = unescape_index_field(cols[2]) else {
            continue;
        };
        let Ok(size_bytes) = cols[3].parse::<u64>() else {
            continue;
        };
        let Some(mime_type) = unescape_index_field(cols[4]) else {
            continue;
        };
        let Ok(modified_ms) = cols[5].parse::<i64>() else {
            continue;
        };
        let blob = LocalFileStore::blob_path(root, id, &name);
        if !blob.exists() {
            continue;
        }
        out.insert(
            id.to_owned(),
            FileInfo {
                id: id.to_owned(),
                folder,
                name,
                size_bytes,
                mime_type,
                modified_ms,
            },
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_file_store_write_list_read_rename_delete_and_limits() {
        let store = MemoryFileStore::with_limits(FileStoreLimits {
            max_file_bytes: 16,
            max_total_bytes: 24,
            max_files: 2,
            max_read_bytes: 12,
        });
        let a = store
            .write_bytes("docs", "Report.pdf", "", b"%PDF-1.7")
            .expect("write a");
        assert_eq!(a.folder, "docs");
        assert_eq!(a.name, "Report.pdf");
        assert_eq!(a.mime_type, "application/pdf");
        assert_eq!(a.size_bytes, 8);
        assert_eq!(store.read_bytes(&a.id, 16).unwrap(), b"%PDF-1.7");
        assert!(store.rename(&a.id, "Final.pdf").unwrap());
        assert_eq!(store.info(&a.id).unwrap().unwrap().name, "Final.pdf");

        // Enforce file and total caps.
        assert!(matches!(
            store.write_bytes("docs", "big.bin", "", &[0u8; 20]),
            Err(FileStoreError::LimitExceeded(_))
        ));
        assert!(store.delete(&a.id).unwrap());
        assert!(store.list(Some("docs")).unwrap().is_empty());
    }

    #[test]
    fn local_file_store_persists_across_reopen_and_cleans_aborted_writes() {
        let dir = std::env::temp_dir().join(format!("perigee_files_test_{}", next_file_id()));
        let _ = fs::remove_dir_all(&dir);
        let store = LocalFileStore::new(&dir).expect("open store");
        let saved = store
            .write_bytes("docs", "notes.txt", "text/plain", b"hello persistent")
            .expect("write");

        let mut aborted = store
            .begin_write("docs", "temp.bin", "application/octet-stream")
            .expect("begin");
        aborted.write_chunk(b"partial").unwrap();
        aborted.abort();
        drop(store);

        // Reopen and verify persistence across restart.
        let reopened = LocalFileStore::new(&dir).expect("reopen");
        let list = reopened.list(Some("docs")).expect("list");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, saved.id);
        assert_eq!(list[0].name, "notes.txt");
        assert_eq!(
            reopened.read_bytes(&saved.id, 1024).unwrap(),
            b"hello persistent"
        );
        let resolved = reopened.resolve(&saved.id).unwrap().unwrap();
        assert!(resolved.path.as_ref().unwrap().exists());

        assert!(reopened.rename(&saved.id, "renamed.md").unwrap());
        let resolved_after = reopened.resolve(&saved.id).unwrap().unwrap();
        assert_eq!(
            resolved_after
                .path
                .as_ref()
                .unwrap()
                .extension()
                .and_then(|e| e.to_str()),
            Some("md")
        );
        assert!(resolved_after.path.as_ref().unwrap().exists());

        assert!(reopened.delete(&saved.id).unwrap());
        assert!(reopened.list(None).unwrap().is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    fn test_dir() -> PathBuf {
        std::env::temp_dir().join(format!("perigee_files_test_{}", next_file_id()))
    }

    fn blobs(dir: &Path) -> usize {
        fs::read_dir(dir.join("blobs")).unwrap().count()
    }

    #[test]
    fn local_file_store_keeps_names_and_folders_across_reopen() {
        let dir = test_dir();
        let names = ["café.pdf", "रिपोर्ट 100%.pdf", "%25 %.txt", "🎓"];
        let store = LocalFileStore::new(&dir).unwrap();
        for name in names {
            store.write_bytes("docs", name, "", b"x").unwrap();
        }
        drop(store);
        let reopened = LocalFileStore::new(&dir).unwrap();
        let mut found: Vec<_> = (reopened.list(None).unwrap().into_iter())
            .map(|info| info.name)
            .collect();
        found.sort();
        let mut expected = names.map(str::to_owned);
        expected.sort();
        assert_eq!(found, expected);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_index_write_changes_nothing() {
        let dir = test_dir();
        let store = LocalFileStore::new(&dir).unwrap();
        let kept = store.write_bytes("docs", "kept.txt", "", b"kept").unwrap();

        // A folder in the place of the temporary index makes every index write fail.
        let blocker = dir.join(INDEX_TMP_FILE);
        fs::create_dir(&blocker).unwrap();
        assert!(store.write_bytes("docs", "new.txt", "", b"new").is_err());
        assert!(store.rename(&kept.id, "renamed.md").is_err());
        assert!(store.delete(&kept.id).is_err());

        let check = |store: &LocalFileStore| {
            assert_eq!(store.list(None).unwrap(), std::slice::from_ref(&kept));
            assert_eq!(store.read_bytes(&kept.id, 64).unwrap(), b"kept");
            assert_eq!(blobs(&dir), 1);
        };
        check(&store);
        drop(store);
        fs::remove_dir(&blocker).unwrap();
        let store = LocalFileStore::new(&dir).unwrap();
        check(&store);

        // It works again.
        assert!(store.rename(&kept.id, "renamed.md").unwrap());
        assert!(store.delete(&kept.id).unwrap());
        assert_eq!(blobs(&dir), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn stores_of_one_folder_share_their_files_and_limits() {
        let dir = test_dir();
        let limits = FileStoreLimits {
            max_files: 2,
            ..FileStoreLimits::default()
        };
        let one = LocalFileStore::open(&dir, limits).unwrap();
        // The same folder under another path.
        let two = LocalFileStore::open(dir.join("blobs").join(".."), limits).unwrap();
        let a = one.write_bytes("docs", "a.txt", "", b"a").unwrap();
        let b = two.write_bytes("docs", "b.txt", "", b"b").unwrap();
        assert_eq!(one.read_bytes(&b.id, 8).unwrap(), b"b");
        assert_eq!(two.read_bytes(&a.id, 8).unwrap(), b"a");
        assert!(matches!(
            one.write_bytes("docs", "c.txt", "", b"c"),
            Err(FileStoreError::LimitExceeded(_))
        ));
        drop((one, two));
        let reopened = LocalFileStore::open(&dir, limits).unwrap();
        assert_eq!(reopened.list(None).unwrap().len(), 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn folder_and_name_validation_blocks_path_traversal() {
        assert!(validate_folder("../escape").is_err());
        assert!(validate_folder("/abs").is_err());
        assert!(validate_folder("a\\b").is_err());
        assert_eq!(validate_folder("docs/2026").unwrap(), "docs/2026");
        assert_eq!(sanitize_file_name("/etc/passwd").unwrap(), "passwd");
        assert!(sanitize_file_name("..").is_err());
        assert!(validate_file_id("../bad").is_err());
    }
}
