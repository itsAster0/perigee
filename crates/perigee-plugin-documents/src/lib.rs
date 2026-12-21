//! Extensible first-party document picker (`@perigee/documents`) and bounded spreadsheet reader
//! (`@perigee/spreadsheets`) plugin.
//!
//! - `@perigee/documents` is gated by the `documents.pick` grant and opens a pluggable OS
//!   [`DocumentPicker`] (Android `ACTION_OPEN_DOCUMENT`, iOS `UIDocumentPickerViewController`,
//!   callback bridge, or [`MockDocumentPicker`]), returning an opaque read-only handle (or `nil`
//!   when the user cancels). Raw filesystem paths never cross into Luau.
//! - `@perigee/spreadsheets` is gated by the `spreadsheets.read` grant and reads rows of text from
//!   an opaque `@perigee/documents:document` handle under strict sheet, row, cell, byte, and
//!   ZIP-expansion limits with cooperative cancellation, never executing formulas or macros.

#![forbid(unsafe_code)]

#[rustfmt::skip]
#[path = "../generated/rust/modules.rs"]
pub mod modules;

mod inflate;
mod picker;
mod xlsx;
mod xml;
mod zip;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use perigee_sdk::{
    Call, CancelFlag, ContextScope, Module, ModuleFactory, Plugin, PluginError, Registrar, Reply,
    SDK_VERSION,
};
use perigee_types::{
    ContextGen, HandleRef, ModuleFault, ModuleSpec, OpId, SessionGen, Value, VersionRange,
};

use crate::modules::{
    DocumentsAdapter, DocumentsModule, Pending, SpreadsheetsAdapter, SpreadsheetsModule, documents,
    spreadsheets,
};

pub use crate::picker::{
    CallbackDocumentPicker, DocumentPicker, DocumentPickerError, MockDocumentPicker, PickRequest,
    PickedDocument, UnavailableDocumentPicker, mock_picker_arc,
};
pub use crate::xlsx::{ParsedSheet, SpreadsheetError, SpreadsheetReadLimits, read_spreadsheet};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn bridge_cancel(cancel: &CancelFlag) -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(cancel.is_cancelled()));
    let cloned = Arc::clone(&stop);
    cancel.on_cancel(move || cloned.store(true, Ordering::Release));
    stop
}

/// Builder for [`DocumentsPlugin`].
pub struct DocumentsPluginBuilder {
    picker: Arc<dyn DocumentPicker>,
    max_document_bytes: usize,
    max_handles: usize,
    spreadsheet_limits: SpreadsheetReadLimits,
}

impl DocumentsPluginBuilder {
    pub fn new(picker: Arc<dyn DocumentPicker>) -> Self {
        Self {
            picker,
            max_document_bytes: 8 * 1024 * 1024,
            max_handles: 8,
            spreadsheet_limits: SpreadsheetReadLimits::default(),
        }
    }

    /// Sets the maximum accepted raw document size in bytes (default: 8 MiB).
    pub fn max_document_bytes(mut self, max_bytes: usize) -> Self {
        self.max_document_bytes = max_bytes.max(1);
        self
    }

    /// Sets the maximum number of live picked document handles per VM context (default: 8).
    pub fn max_handles(mut self, max_handles: usize) -> Self {
        self.max_handles = max_handles.max(1);
        self
    }

    /// Configures the hard bounds used by `@perigee/spreadsheets` (`rows`).
    pub fn spreadsheet_limits(mut self, limits: SpreadsheetReadLimits) -> Self {
        self.spreadsheet_limits = limits;
        self
    }

    pub fn build(self) -> DocumentsPlugin {
        DocumentsPlugin {
            shared: Arc::new(DocumentsShared {
                picker: self.picker,
                max_document_bytes: self.max_document_bytes,
                max_handles: self.max_handles,
                spreadsheet_limits: self.spreadsheet_limits,
                store: Mutex::new(BTreeMap::new()),
            }),
        }
    }
}

struct DocumentsShared {
    picker: Arc<dyn DocumentPicker>,
    max_document_bytes: usize,
    max_handles: usize,
    spreadsheet_limits: SpreadsheetReadLimits,
    store: Mutex<BTreeMap<(ContextGen, HandleRef), Arc<PickedDocument>>>,
}

impl DocumentsShared {
    fn count_for_context(&self, context: ContextGen) -> usize {
        lock(&self.store)
            .keys()
            .filter(|(ctx, _)| *ctx == context)
            .count()
    }

    fn insert(&self, context: ContextGen, handle: HandleRef, doc: Arc<PickedDocument>) {
        lock(&self.store).insert((context, handle), doc);
    }

    fn get(&self, context: ContextGen, handle: HandleRef) -> Option<Arc<PickedDocument>> {
        lock(&self.store).get(&(context, handle)).cloned()
    }

    fn remove(&self, context: ContextGen, handle: HandleRef) -> bool {
        lock(&self.store).remove(&(context, handle)).is_some()
    }

    fn clear_context(&self, context: ContextGen) {
        lock(&self.store).retain(|(ctx, _), _| *ctx != context);
    }
}

/// First-party pluggable plugin registering `@perigee/documents` and `@perigee/spreadsheets`.
#[derive(Clone)]
pub struct DocumentsPlugin {
    shared: Arc<DocumentsShared>,
}

impl Default for DocumentsPlugin {
    fn default() -> Self {
        Self::builder(Arc::new(UnavailableDocumentPicker)).build()
    }
}

impl DocumentsPlugin {
    pub fn builder(picker: Arc<dyn DocumentPicker>) -> DocumentsPluginBuilder {
        DocumentsPluginBuilder::new(picker)
    }

    pub fn with_picker(picker: Arc<dyn DocumentPicker>) -> Self {
        Self::builder(picker).build()
    }
}

impl Plugin for DocumentsPlugin {
    fn id(&self) -> &'static str {
        "@perigee/documents"
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar) -> Result<(), PluginError> {
        registrar.module(Arc::new(DocumentsFactory {
            spec: documents::spec(),
            shared: Arc::clone(&self.shared),
        }));
        registrar.module_script(documents::NAME, documents::SCRIPT);

        registrar.module(Arc::new(SpreadsheetsFactory {
            spec: spreadsheets::spec(),
            shared: Arc::clone(&self.shared),
        }));
        registrar.module_script(spreadsheets::NAME, spreadsheets::SCRIPT);
        Ok(())
    }
}

struct DocumentsFactory {
    spec: ModuleSpec,
    shared: Arc<DocumentsShared>,
}

impl ModuleFactory for DocumentsFactory {
    fn spec(&self) -> &ModuleSpec {
        &self.spec
    }

    fn open(&self, scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(DocumentsModuleInstance(DocumentsAdapter(
            DocumentsInstance {
                context: scope.context,
                shared: Arc::clone(&self.shared),
                vacant_handles: Arc::new(Mutex::new(Vec::new())),
            },
        ))))
    }
}

struct DocumentsInstance {
    context: ContextGen,
    shared: Arc<DocumentsShared>,
    vacant_handles: Arc<Mutex<Vec<HandleRef>>>,
}

impl DocumentsInstance {
    fn reclaim_vacant_handles(&self, cx: &mut Call<'_>) {
        let stale: Vec<HandleRef> = {
            let mut guard = lock(&self.vacant_handles);
            std::mem::take(&mut *guard)
        };
        for handle in stale {
            self.shared.remove(self.context, handle);
            let _ = cx.close_handle(handle);
        }
    }
}

impl DocumentsModule for DocumentsInstance {
    fn pick(
        &mut self,
        cx: &mut Call<'_>,
        args: documents::PickArgs,
    ) -> Result<Pending<documents::PickResult>, ModuleFault> {
        self.reclaim_vacant_handles(cx);
        if self.shared.count_for_context(self.context) >= self.shared.max_handles {
            return Err(ModuleFault::limit("maximum open document handles reached"));
        }
        let mime_types: Vec<String> = args
            .mime_types
            .unwrap_or_default()
            .into_iter()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect();
        if mime_types.len() > 32 {
            return Err(ModuleFault::invalid_argument(
                "mime_types may contain at most 32 entries",
            ));
        }
        let handle = cx.register_handle("document", &["documents.pick"])?;
        let context = self.context;
        let shared = Arc::clone(&self.shared);
        let vacant = Arc::clone(&self.vacant_handles);
        let max_bytes = self.shared.max_document_bytes;
        let request = PickRequest {
            mime_types,
            max_bytes,
        };

        Ok(Pending::worker(move |cancel| {
            let stop = bridge_cancel(&cancel);
            let picked = shared.picker.pick(&request, &stop);
            match picked {
                Ok(Some(doc)) => {
                    if stop.load(Ordering::Acquire) {
                        lock(&vacant).push(handle);
                        return Ok(documents::PickResult(None));
                    }
                    if doc.bytes.len() > max_bytes {
                        lock(&vacant).push(handle);
                        return Err(ModuleFault::limit(
                            "picked document exceeds maximum allowed size",
                        ));
                    }
                    let safe_name = doc
                        .name
                        .rsplit(['/', '\\'])
                        .next()
                        .unwrap_or("document")
                        .to_owned();
                    let sanitized = PickedDocument {
                        name: safe_name,
                        mime_type: doc.mime_type,
                        bytes: doc.bytes,
                    };
                    shared.insert(context, handle, Arc::new(sanitized));
                    Ok(documents::PickResult(Some(handle)))
                }
                Ok(None) => {
                    lock(&vacant).push(handle);
                    Ok(documents::PickResult(None))
                }
                Err(err) => {
                    lock(&vacant).push(handle);
                    Err(match err {
                        DocumentPickerError::Unavailable(_) => {
                            ModuleFault::unavailable("document picker unavailable")
                        }
                        DocumentPickerError::TooLarge(_) => {
                            ModuleFault::limit("picked document exceeds maximum allowed size")
                        }
                        DocumentPickerError::Io(_) => {
                            ModuleFault::unavailable("failed to read picked document")
                        }
                    })
                }
            }
        }))
    }

    fn info(
        &mut self,
        cx: &mut Call<'_>,
        args: documents::InfoArgs,
    ) -> Result<documents::InfoResult, ModuleFault> {
        self.reclaim_vacant_handles(cx);
        cx.verify_handle(args.document, "document")?;
        let doc = self
            .shared
            .get(self.context, args.document)
            .ok_or_else(|| ModuleFault::stale_handle("document handle is closed or unknown"))?;
        Ok(documents::InfoResult {
            name: doc.name.clone(),
            mime_type: doc.mime_type.clone(),
            size_bytes: doc.bytes.len() as i64,
        })
    }

    fn close(
        &mut self,
        cx: &mut Call<'_>,
        args: documents::CloseArgs,
    ) -> Result<documents::CloseResult, ModuleFault> {
        self.reclaim_vacant_handles(cx);
        cx.verify_handle(args.document, "document")?;
        let removed = self.shared.remove(self.context, args.document);
        cx.close_handle(args.document)?;
        Ok(removed)
    }

    fn on_session_change(&mut self, _session: SessionGen) {
        self.shared.clear_context(self.context);
    }
}

struct DocumentsModuleInstance(DocumentsAdapter<DocumentsInstance>);

impl Module for DocumentsModuleInstance {
    fn call(&mut self, cx: &mut Call<'_>, op: OpId, args: Value) -> Result<Reply, ModuleFault> {
        self.0.call(cx, op, args)
    }

    fn on_session_change(&mut self, session: SessionGen) {
        self.0.on_session_change(session);
    }

    fn release_handle(&mut self, handle: HandleRef) {
        self.0.0.shared.remove(self.0.0.context, handle);
    }
}

impl Drop for DocumentsModuleInstance {
    fn drop(&mut self) {
        self.0.0.shared.clear_context(self.0.0.context);
    }
}

struct SpreadsheetsFactory {
    spec: ModuleSpec,
    shared: Arc<DocumentsShared>,
}

impl ModuleFactory for SpreadsheetsFactory {
    fn spec(&self) -> &ModuleSpec {
        &self.spec
    }

    fn open(&self, scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(SpreadsheetsAdapter(SpreadsheetsInstance {
            context: scope.context,
            shared: Arc::clone(&self.shared),
        })))
    }
}

struct SpreadsheetsInstance {
    context: ContextGen,
    shared: Arc<DocumentsShared>,
}

fn bounded_limit(
    requested: Option<i64>,
    default_val: usize,
    hard_cap: usize,
    err_detail: &'static str,
) -> Result<usize, ModuleFault> {
    match requested {
        None => Ok(default_val.min(hard_cap).max(1)),
        Some(v) if v <= 0 => Err(ModuleFault::invalid_argument(err_detail)),
        Some(v) => Ok((v as usize).min(hard_cap)),
    }
}

impl SpreadsheetsModule for SpreadsheetsInstance {
    fn rows(
        &mut self,
        cx: &mut Call<'_>,
        args: spreadsheets::RowsArgs,
    ) -> Result<Pending<spreadsheets::RowsResult>, ModuleFault> {
        cx.verify_foreign_handle(args.document, documents::NAME, "document")?;
        let doc = self
            .shared
            .get(self.context, args.document)
            .ok_or_else(|| ModuleFault::stale_handle("document handle is closed or unknown"))?;

        let base = self.shared.spreadsheet_limits;
        let limits = SpreadsheetReadLimits {
            max_sheets: bounded_limit(
                args.max_sheets,
                base.max_sheets,
                base.max_sheets.max(16),
                "max_sheets must be a positive integer",
            )?,
            max_rows: bounded_limit(
                args.max_rows,
                base.max_rows,
                base.max_rows.max(5_000),
                "max_rows must be a positive integer",
            )?,
            max_cells: bounded_limit(
                args.max_cells,
                base.max_cells,
                base.max_cells.max(100_000),
                "max_cells must be a positive integer",
            )?,
            ..base
        };

        Ok(Pending::worker(move |cancel| {
            let stop = bridge_cancel(&cancel);
            let parsed = read_spreadsheet(&doc.bytes, &doc.mime_type, &doc.name, limits, &stop)
                .map_err(|err| match err {
                    SpreadsheetError::Cancelled => {
                        ModuleFault::cancelled("spreadsheet read cancelled")
                    }
                    SpreadsheetError::LimitExceeded(msg) => ModuleFault::limit(msg),
                    SpreadsheetError::InvalidFormat(msg) => ModuleFault::invalid_argument(msg),
                })?;
            Ok(parsed
                .into_iter()
                .map(|sheet| spreadsheets::RowsResultItem {
                    name: sheet.name,
                    rows: sheet.rows,
                    truncated: sheet.truncated,
                })
                .collect())
        }))
    }
}
