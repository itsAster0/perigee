//! Pluggable OS document picker traits, request/response types, and test/callback adapters.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Request passed to [`DocumentPicker::pick`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickRequest {
    /// Requested MIME types (empty means any openable document).
    pub mime_types: Vec<String>,
    /// Maximum allowed file size in bytes enforced by the plugin and native picker adapter.
    pub max_bytes: usize,
}

/// One document selected by the user through the OS document picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickedDocument {
    /// Safe display file name (never a raw filesystem path).
    pub name: String,
    /// MIME type reported by the OS or inferred from the file extension.
    pub mime_type: String,
    /// Raw file bytes read within [`PickRequest::max_bytes`].
    pub bytes: Vec<u8>,
}

/// Failure modes returned by a [`DocumentPicker`] implementation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentPickerError {
    /// No OS picker is available in this environment (e.g. headless mode).
    Unavailable(String),
    /// The selected document exceeded [`PickRequest::max_bytes`].
    TooLarge(String),
    /// Failed to read the selected document from the OS provider.
    Io(String),
}

/// Pluggable host adapter opening the OS document picker (Android `ACTION_OPEN_DOCUMENT`,
/// iOS `UIDocumentPickerViewController`, desktop dialog, or [`MockDocumentPicker`]).
pub trait DocumentPicker: Send + Sync {
    /// Opens the picker and returns `Ok(Some(doc))` when the user chooses a document,
    /// `Ok(None)` when the user cancels (or `cancel` is triggered), or `Err(...)` on failure.
    fn pick(
        &self,
        request: &PickRequest,
        cancel: &AtomicBool,
    ) -> Result<Option<PickedDocument>, DocumentPickerError>;
}

/// Closure-backed [`DocumentPicker`] for easy FFI / platform bridge integration.
pub struct CallbackDocumentPicker<F> {
    func: F,
}

impl<F> CallbackDocumentPicker<F>
where
    F: Fn(&PickRequest, &AtomicBool) -> Result<Option<PickedDocument>, DocumentPickerError>
        + Send
        + Sync,
{
    pub fn new(func: F) -> Self {
        Self { func }
    }
}

impl<F> DocumentPicker for CallbackDocumentPicker<F>
where
    F: Fn(&PickRequest, &AtomicBool) -> Result<Option<PickedDocument>, DocumentPickerError>
        + Send
        + Sync,
{
    fn pick(
        &self,
        request: &PickRequest,
        cancel: &AtomicBool,
    ) -> Result<Option<PickedDocument>, DocumentPickerError> {
        (self.func)(request, cancel)
    }
}

/// Default picker used when no OS picker has been wired into the host.
#[derive(Debug, Default)]
pub struct UnavailableDocumentPicker;

impl DocumentPicker for UnavailableDocumentPicker {
    fn pick(
        &self,
        _request: &PickRequest,
        _cancel: &AtomicBool,
    ) -> Result<Option<PickedDocument>, DocumentPickerError> {
        Err(DocumentPickerError::Unavailable(
            "no OS document picker is configured for this host".to_owned(),
        ))
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Deterministic queue-backed [`DocumentPicker`] for headless and unit tests.
#[derive(Default)]
pub struct MockDocumentPicker {
    responses: Mutex<VecDeque<Result<Option<PickedDocument>, DocumentPickerError>>>,
    requests: Mutex<Vec<PickRequest>>,
}

impl MockDocumentPicker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_document(&self, doc: PickedDocument) {
        lock(&self.responses).push_back(Ok(Some(doc)));
    }

    pub fn push_cancel(&self) {
        lock(&self.responses).push_back(Ok(None));
    }

    pub fn push_error(&self, err: DocumentPickerError) {
        lock(&self.responses).push_back(Err(err));
    }

    pub fn recorded_requests(&self) -> Vec<PickRequest> {
        lock(&self.requests).clone()
    }
}

impl DocumentPicker for MockDocumentPicker {
    fn pick(
        &self,
        request: &PickRequest,
        cancel: &AtomicBool,
    ) -> Result<Option<PickedDocument>, DocumentPickerError> {
        lock(&self.requests).push(request.clone());
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        lock(&self.responses).pop_front().unwrap_or(Ok(None))
    }
}

/// Helper wrapping an `Arc<MockDocumentPicker>` as `Arc<dyn DocumentPicker>`.
pub fn mock_picker_arc(mock: &Arc<MockDocumentPicker>) -> Arc<dyn DocumentPicker> {
    Arc::clone(mock) as Arc<dyn DocumentPicker>
}
