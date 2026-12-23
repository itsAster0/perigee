//! These macros expand only in an app bridge, the one layer that can link
//! plugins and FFI together. Each adapter can be selected independently.

/// Export system actions and adapt the same callbacks for file export.
#[macro_export]
macro_rules! platform_system {
    () => {
        pub mod platform_system {
            use perigee_ffi::{PerigeeHostError, export};
            use perigee_plugin_system::{
                AppSettingsPage, DeviceOwnerAuthStatus, HapticKind, SavedCredential,
                SystemActionError, SystemActions,
            };
            use perigee_sdk::{CancelFlag, FileExporter, FileStoreError, ResolvedFile};
            use std::sync::Arc;
            /// One app-owned file handed to the host: its on-disk path, display name and MIME type.
            #[boltffi::data]
            #[derive(Clone, Debug)]
            pub struct PlatformFile {
                pub path: String,
                pub name: String,
                pub mime_type: String,
            }

            /// Generic OS actions implemented by the host: open a file in another app, the share sheet,
            /// opening a URL, and saving a copy to user-visible storage (Downloads / Files).
            #[export]
            pub trait PlatformSystemActions: Send + Sync {
                fn open_file(&self, file: PlatformFile) -> Result<bool, PerigeeHostError>;

                fn print_file(&self, file: PlatformFile) -> Result<bool, PerigeeHostError>;

                fn share(
                    &self,
                    files: Vec<PlatformFile>,
                    text: Option<String>,
                    title: Option<String>,
                ) -> Result<bool, PerigeeHostError>;

                fn open_url(&self, url: String, in_app: bool) -> Result<bool, PerigeeHostError>;

                /// Opens one of this app's own OS settings pages (`details`, `notifications`, or
                /// `promoted_notifications`), falling back to `details`.
                fn open_app_settings(&self, page: String) -> Result<bool, PerigeeHostError>;

                fn export_file(&self, file: PlatformFile) -> Result<bool, PerigeeHostError>;

                /// A semantic haptic cue: `tick`, `toggle_on`, `toggle_off`, `confirm`, `reject`,
                /// `threshold`, `long_press` or `open`.
                fn haptic(&self, kind: String) -> Result<bool, PerigeeHostError>;

                /// Biometric or device-credential check; blocks the worker until the prompt settles.
                fn confirm_device_owner(&self, reason: String) -> Result<bool, PerigeeHostError>;

                /// The same check with its outcome: `passed`, `cancelled`, `no_lock` or `unavailable`.
                fn confirm_device_owner_status(
                    &self,
                    reason: String,
                ) -> Result<String, PerigeeHostError>;

                fn copy_text(
                    &self,
                    text: String,
                    label: Option<String>,
                    sensitive: bool,
                ) -> Result<bool, PerigeeHostError>;

                /// Plain text on the clipboard, or `None`. Read it only here: the OS may show the
                /// user every read.
                fn read_text(&self) -> Result<Option<String>, PerigeeHostError>;

                /// Offers the pair to the platform password manager.
                fn save_credentials(
                    &self,
                    username: String,
                    password: String,
                ) -> Result<bool, PerigeeHostError>;

                /// Lets the user pick a pair saved in the platform password manager.
                fn pick_credentials(
                    &self,
                    domain: Option<String>,
                ) -> Result<Option<PlatformCredential>, PerigeeHostError>;
            }

            /// A username and password from the platform password manager.
            #[boltffi::data]
            #[derive(Clone, PartialEq, Eq)]
            pub struct PlatformCredential {
                pub username: String,
                pub password: String,
            }
            fn platform_file(file: &ResolvedFile) -> Option<PlatformFile> {
                Some(PlatformFile {
                    path: file.path.as_ref()?.to_string_lossy().into_owned(),
                    name: file.info.name.clone(),
                    mime_type: file.info.mime_type.clone(),
                })
            }

            fn host_failed(_: PerigeeHostError) -> SystemActionError {
                SystemActionError::Failed("the host could not complete the action".into())
            }

            fn not_on_disk() -> SystemActionError {
                SystemActionError::Unavailable("the file is not stored on disk".into())
            }
            /// [`SystemActions`] over the host's [`PlatformSystemActions`].
            pub struct HostSystemActions(pub Arc<dyn PlatformSystemActions>);

            impl SystemActions for HostSystemActions {
                fn open_file(
                    &self,
                    file: &ResolvedFile,
                    cancel: &CancelFlag,
                ) -> Result<bool, SystemActionError> {
                    if cancel.is_cancelled() {
                        return Err(SystemActionError::Cancelled);
                    }
                    let file = platform_file(file).ok_or_else(not_on_disk)?;
                    self.0.open_file(file).map_err(host_failed)
                }

                fn print_file(
                    &self,
                    file: &ResolvedFile,
                    cancel: &CancelFlag,
                ) -> Result<bool, SystemActionError> {
                    if cancel.is_cancelled() {
                        return Err(SystemActionError::Cancelled);
                    }
                    let file = platform_file(file).ok_or_else(not_on_disk)?;
                    self.0.print_file(file).map_err(host_failed)
                }

                fn share(
                    &self,
                    request: &perigee_plugin_system::ShareRequest,
                    cancel: &CancelFlag,
                ) -> Result<bool, SystemActionError> {
                    if cancel.is_cancelled() {
                        return Err(SystemActionError::Cancelled);
                    }
                    let files = request
                        .files
                        .iter()
                        .map(platform_file)
                        .collect::<Option<Vec<_>>>()
                        .ok_or_else(not_on_disk)?;
                    self.0
                        .share(files, request.text.clone(), request.title.clone())
                        .map_err(host_failed)
                }

                fn open_url(
                    &self,
                    url: &str,
                    in_app: bool,
                    cancel: &CancelFlag,
                ) -> Result<bool, SystemActionError> {
                    if cancel.is_cancelled() {
                        return Err(SystemActionError::Cancelled);
                    }
                    self.0.open_url(url.to_owned(), in_app).map_err(host_failed)
                }

                fn open_app_settings(
                    &self,
                    page: AppSettingsPage,
                    cancel: &CancelFlag,
                ) -> Result<bool, SystemActionError> {
                    if cancel.is_cancelled() {
                        return Err(SystemActionError::Cancelled);
                    }
                    self.0
                        .open_app_settings(page.as_str().to_owned())
                        .map_err(host_failed)
                }

                fn haptic(&self, kind: HapticKind) -> bool {
                    let kind = match kind {
                        HapticKind::Tick => "tick",
                        HapticKind::ToggleOn => "toggle_on",
                        HapticKind::ToggleOff => "toggle_off",
                        HapticKind::Confirm => "confirm",
                        HapticKind::Reject => "reject",
                        HapticKind::Threshold => "threshold",
                        HapticKind::LongPress => "long_press",
                        HapticKind::Open => "open",
                    };
                    self.0.haptic(kind.to_owned()).unwrap_or(false)
                }

                fn confirm_device_owner(
                    &self,
                    reason: &str,
                    cancel: &CancelFlag,
                ) -> Result<bool, SystemActionError> {
                    if cancel.is_cancelled() {
                        return Err(SystemActionError::Cancelled);
                    }
                    self.0
                        .confirm_device_owner(reason.to_owned())
                        .map_err(host_failed)
                }

                fn confirm_device_owner_status(
                    &self,
                    reason: &str,
                    cancel: &CancelFlag,
                ) -> Result<DeviceOwnerAuthStatus, SystemActionError> {
                    if cancel.is_cancelled() {
                        return Err(SystemActionError::Cancelled);
                    }
                    let status = self
                        .0
                        .confirm_device_owner_status(reason.to_owned())
                        .map_err(host_failed)?;
                    Ok(match status.as_str() {
                        "passed" => DeviceOwnerAuthStatus::Passed,
                        "cancelled" => DeviceOwnerAuthStatus::Cancelled,
                        "no_lock" => DeviceOwnerAuthStatus::NoLock,
                        _ => DeviceOwnerAuthStatus::Unavailable,
                    })
                }

                fn copy_text(
                    &self,
                    text: &str,
                    label: Option<&str>,
                    sensitive: bool,
                    cancel: &CancelFlag,
                ) -> Result<bool, SystemActionError> {
                    if cancel.is_cancelled() {
                        return Err(SystemActionError::Cancelled);
                    }
                    self.0
                        .copy_text(text.to_owned(), label.map(str::to_owned), sensitive)
                        .map_err(host_failed)
                }

                fn read_text(
                    &self,
                    cancel: &CancelFlag,
                ) -> Result<Option<String>, SystemActionError> {
                    if cancel.is_cancelled() {
                        return Err(SystemActionError::Cancelled);
                    }
                    self.0.read_text().map_err(host_failed)
                }

                fn save_credentials(
                    &self,
                    username: &str,
                    password: &str,
                    cancel: &CancelFlag,
                ) -> Result<bool, SystemActionError> {
                    if cancel.is_cancelled() {
                        return Err(SystemActionError::Cancelled);
                    }
                    self.0
                        .save_credentials(username.to_owned(), password.to_owned())
                        .map_err(host_failed)
                }

                fn pick_credentials(
                    &self,
                    domain: Option<&str>,
                    cancel: &CancelFlag,
                ) -> Result<Option<SavedCredential>, SystemActionError> {
                    if cancel.is_cancelled() {
                        return Err(SystemActionError::Cancelled);
                    }
                    let picked = self
                        .0
                        .pick_credentials(domain.map(str::to_owned))
                        .map_err(host_failed)?;
                    Ok(picked.map(|c| SavedCredential {
                        username: c.username,
                        password: c.password,
                    }))
                }
            }

            /// `files.export`: hands the stored file to the host to copy into Downloads / Files.
            pub struct PlatformExporter(pub Arc<dyn PlatformSystemActions>);

            impl FileExporter for PlatformExporter {
                fn export_file(
                    &self,
                    file: &ResolvedFile,
                    _bytes: &[u8],
                    cancel: &CancelFlag,
                ) -> Result<bool, FileStoreError> {
                    if cancel.is_cancelled() {
                        return Ok(false);
                    }
                    let Some(file) = platform_file(file) else {
                        return Err(FileStoreError::Unavailable(
                            "the file is not stored on disk".into(),
                        ));
                    };
                    self.0.export_file(file).map_err(|_| {
                        FileStoreError::Io("the host could not export the file".into())
                    })
                }
            }
        }
    };
}

/// Export the OS file picker callback and enforce the requested byte limit.
#[macro_export]
macro_rules! platform_picker {
    () => {
        pub mod platform_picker {
            use perigee_ffi::{PerigeeHostError, export};
            use perigee_plugin_documents::{
                DocumentPicker, DocumentPickerError, PickRequest, PickedDocument,
            };
            use std::sync::Arc;
            use std::sync::atomic::{AtomicBool, Ordering};
            /// One native selection. A cancelled picker returns no document.
            #[boltffi::data]
            #[derive(Clone)]
            pub struct SelectedFile {
                pub name: String,
                pub mime_type: String,
                pub bytes: Vec<u8>,
            }

            #[export]
            pub trait PlatformPicker: Send + Sync {
                fn select_file(
                    &self,
                    mime_types: Vec<String>,
                    max_bytes: i32,
                ) -> Result<Option<SelectedFile>, PerigeeHostError>;
            }

            pub struct HostPicker(pub Arc<dyn PlatformPicker>);
            impl DocumentPicker for HostPicker {
                fn pick(
                    &self,
                    req: &PickRequest,
                    cancel: &AtomicBool,
                ) -> Result<Option<PickedDocument>, DocumentPickerError> {
                    if cancel.load(Ordering::Acquire) {
                        return Ok(None);
                    }
                    let selected = self
                        .0
                        .select_file(
                            req.mime_types.clone(),
                            req.max_bytes.min(i32::MAX as usize) as i32,
                        )
                        .map_err(|_| DocumentPickerError::Io("document selection failed".into()))?;
                    if cancel.load(Ordering::Acquire) {
                        return Ok(None);
                    }
                    selected
                        .map(|file| {
                            if file.bytes.len() > req.max_bytes {
                                return Err(DocumentPickerError::TooLarge(
                                    "document exceeds limit".into(),
                                ));
                            }
                            Ok(PickedDocument {
                                name: file.name,
                                mime_type: file.mime_type,
                                bytes: file.bytes,
                            })
                        })
                        .transpose()
                }
            }
        }
    };
}

/// Export a device key callback. Errors and wrong-length keys fail closed.
#[macro_export]
macro_rules! platform_device_key {
    () => {
        pub mod platform_device_key {
            use perigee_ffi::{PerigeeHostError, export};
            use perigee_plugin_storage::{DeviceKeyProvider, StorageError};
            use std::sync::Arc;
            #[export]
            pub trait PlatformDeviceKey: Send + Sync {
                fn load_or_create(&self) -> Result<Vec<u8>, PerigeeHostError>;
            }
            pub struct HostDeviceKey(pub Arc<dyn PlatformDeviceKey>);
            impl DeviceKeyProvider for HostDeviceKey {
                fn load_or_create(&self) -> Result<[u8; 32], StorageError> {
                    self.0
                        .load_or_create()
                        .map_err(|_| StorageError::Cipher("device key unavailable".into()))?
                        .try_into()
                        .map_err(|_| StorageError::Cipher("invalid device key size".into()))
                }
            }
        }
    };
}

/// Export single-hop callbacks for the native streaming clients.
#[macro_export]
macro_rules! platform_http {
    () => {
        pub mod platform_http {
            use perigee_ffi::{PerigeeHostError, export};
            use perigee_plugin_http::{
                HttpFeatures, HttpStack, HttpTransportError as Error, PlatformHttpHead,
                TransportRequest,
            };
            use std::sync::Arc;
            /// One HTTP header key/value pair passed across the FFI boundary.
            #[boltffi::data]
            #[derive(Clone, PartialEq, Eq)]
            pub struct PlatformHttpHeader {
                pub name: String,
                pub value: String,
            }

            /// Single-hop HTTP request executed by the host OS HTTP stack (no auto-redirects).
            #[boltffi::data]
            #[derive(Clone)]
            pub struct PlatformHttpRequest {
                pub request_id: i64,
                pub method: String,
                pub url: String,
                pub headers: Vec<PlatformHttpHeader>,
                pub body: Vec<u8>,
                pub timeout_ms: i32,
                pub max_response_bytes: i32,
                pub extra_ca_pems: Vec<Vec<u8>>,
                /// Also trust the CAs that the user installed.
                pub inspect: bool,
                /// Only set after `has_http_engine` said yes.
                pub http_engine: bool,
            }

            #[boltffi::data]
            #[derive(Clone)]
            pub struct PlatformHttpResult {
                pub status: i32,
                pub headers: Vec<PlatformHttpHeader>,
                pub bytes: Vec<u8>,
                pub error_kind: String,
                pub limit: i64,
            }
            #[export]
            pub trait PlatformHttpClient: Send + Sync {
                fn has_http_engine(&self) -> Result<bool, PerigeeHostError>;
                fn prepare(&self, request: PlatformHttpRequest) -> Result<(), PerigeeHostError>;
                fn response_head(
                    &self,
                    request_id: i64,
                ) -> Result<PlatformHttpResult, PerigeeHostError>;
                fn read(&self, request_id: i64) -> Result<PlatformHttpResult, PerigeeHostError>;
                fn cancel(&self, request_id: i64) -> Result<(), PerigeeHostError>;
                fn close(&self, request_id: i64) -> Result<(), PerigeeHostError>;
            }

            pub struct HostHttpClient(pub Arc<dyn PlatformHttpClient>);
            fn failed(_: PerigeeHostError) -> Error {
                Error::Network("native HTTP callback failed".into())
            }
            fn checked(
                result: Result<PlatformHttpResult, PerigeeHostError>,
            ) -> Result<PlatformHttpResult, Error> {
                let r = result.map_err(failed)?;
                match r.error_kind.as_str() {
                    "" => Ok(r),
                    "cancelled" => Err(Error::Cancelled),
                    "timeout" => Err(Error::Timeout("native HTTP timeout".into())),
                    "too_large" => Err(Error::ResponseTooLarge(r.limit.max(0) as usize)),
                    _ => Err(Error::Network("native HTTP request failed".into())),
                }
            }
            impl perigee_plugin_http::PlatformHttpClient for HostHttpClient {
                fn features(&self) -> HttpFeatures {
                    HttpFeatures {
                        inspect: true,
                        http_engine: self.0.has_http_engine().unwrap_or(false),
                    }
                }
                fn prepare(
                    &self,
                    id: i64,
                    req: &TransportRequest,
                    pems: &[Vec<u8>],
                ) -> Result<(), Error> {
                    self.0
                        .prepare(PlatformHttpRequest {
                            request_id: id,
                            method: req.method.as_str().into(),
                            url: req.url.clone(),
                            headers: req
                                .headers
                                .iter()
                                .map(|(name, value)| PlatformHttpHeader {
                                    name: name.clone(),
                                    value: value.clone(),
                                })
                                .collect(),
                            body: req.body.clone(),
                            timeout_ms: req.timeout_ms.clamp(1, i32::MAX as u64) as i32,
                            max_response_bytes: req.max_response_bytes.min(i32::MAX as usize)
                                as i32,
                            extra_ca_pems: pems.to_vec(),
                            inspect: req.options.inspect,
                            http_engine: req.options.stack == HttpStack::HttpEngine,
                        })
                        .map_err(failed)
                }
                fn open(&self, id: i64) -> Result<PlatformHttpHead, Error> {
                    let head = checked(self.0.response_head(id))?;
                    Ok(PlatformHttpHead {
                        status: u16::try_from(head.status).unwrap_or_default(),
                        headers: head
                            .headers
                            .into_iter()
                            .map(|hdr| (hdr.name, hdr.value))
                            .collect(),
                    })
                }
                fn read(&self, id: i64) -> Result<Vec<u8>, Error> {
                    Ok(checked(self.0.read(id))?.bytes)
                }
                fn cancel(&self, id: i64) {
                    let _ = self.0.cancel(id);
                }
                fn close(&self, id: i64) {
                    let _ = self.0.close(id);
                }
            }
        }
    };
}

/// Export the host's byte streams for `@perigee/websocket`.
#[macro_export]
macro_rules! platform_websocket {
    () => {
        pub mod platform_websocket {
            use perigee_ffi::{PerigeeHostError, export};
            use perigee_plugin_websocket::{SocketTarget, StreamError};
            use std::sync::Arc;

            /// Bytes, or why there are none. Neither means the end of the stream.
            #[boltffi::data]
            #[derive(Clone)]
            pub struct PlatformSocketBytes {
                pub bytes: Vec<u8>,
                pub error_kind: String,
            }

            /// `connect` and `write` return an error kind: `network`, `timeout`, or empty if it worked.
            #[export]
            pub trait PlatformSockets: Send + Sync {
                fn prepare(
                    &self,
                    id: i64,
                    host: String,
                    port: i32,
                    tls: bool,
                    write_timeout_ms: i32,
                ) -> Result<(), PerigeeHostError>;
                fn connect(&self, id: i64) -> Result<String, PerigeeHostError>;
                fn read(&self, id: i64) -> Result<PlatformSocketBytes, PerigeeHostError>;
                fn write(&self, id: i64, bytes: Vec<u8>) -> Result<String, PerigeeHostError>;
                fn close(&self, id: i64) -> Result<(), PerigeeHostError>;
            }

            pub struct HostSockets(pub Arc<dyn PlatformSockets>);

            fn failed(_: PerigeeHostError) -> StreamError {
                StreamError::Network
            }

            fn check(error_kind: &str) -> Result<(), StreamError> {
                match error_kind {
                    "" => Ok(()),
                    "timeout" => Err(StreamError::Timeout),
                    _ => Err(StreamError::Network),
                }
            }

            impl perigee_plugin_websocket::PlatformSockets for HostSockets {
                fn prepare(&self, id: i64, target: &SocketTarget) -> Result<(), StreamError> {
                    let timeout = target.write_timeout_ms.clamp(1, i32::MAX as u64) as i32;
                    let (host, port) = (target.host.clone(), i32::from(target.port));
                    (self.0.prepare(id, host, port, target.tls, timeout)).map_err(failed)
                }
                fn open(&self, id: i64) -> Result<(), StreamError> {
                    check(&self.0.connect(id).map_err(failed)?)
                }
                fn read(&self, id: i64) -> Result<Vec<u8>, StreamError> {
                    let answer = self.0.read(id).map_err(failed)?;
                    check(&answer.error_kind).map(|()| answer.bytes)
                }
                fn write(&self, id: i64, bytes: &[u8]) -> Result<(), StreamError> {
                    check(&self.0.write(id, bytes.to_vec()).map_err(failed)?)
                }
                fn close(&self, id: i64) {
                    let _ = self.0.close(id);
                }
            }
        }
    };
}

/// Local notifications selected by the app bridge.
#[macro_export]
macro_rules! platform_notifications {
    () => {
        pub mod platform_notifications {
            use perigee_ffi::{PerigeeHostError, export};
            use perigee_plugin_notifications::{
                EventSignal, Frame, FrameSet, Notifications, Signal,
                modules::notifications::{
                    ChannelArgs, DrainEventsResult, DrainEventsResultItem, PostArgs,
                    PostArgsActions, PostArgsActionsKind, PostArgsBodyToneTone, PostArgsProgress,
                    PostArgsProgressPointTones, PostArgsProgressSegmentTones,
                    PostArgsTitleToneTone, PromotedStatusResult, WatchOpenedResult,
                    WatchOpenedResultSource,
                },
            };
            use perigee_types::ModuleFault;
            use std::sync::{Arc, OnceLock};

            /// `keys` and `values` are the pairs of `params`. An absent time is 0.
            #[boltffi::data]
            #[derive(Clone)]
            pub struct LocalNotification {
                pub id: String,
                pub channel: String,
                pub title: String,
                pub body: String,
                pub title_tone: Option<LocalNotificationTone>,
                pub body_tone: Option<LocalNotificationTone>,
                pub at_ms: i64,
                pub route: String,
                pub keys: Vec<String>,
                pub values: Vec<String>,
                pub big_text: Option<String>,
                pub lines: Vec<String>,
                pub sub_text: Option<String>,
                pub short_text: Option<String>,
                pub countdown_to_ms: Option<i64>,
                pub ongoing: bool,
                pub only_alert_once: bool,
                pub auto_cancel: bool,
                pub timeout_ms: i64,
                pub progress: Option<LocalNotificationProgress>,
                pub actions: Vec<LocalNotificationAction>,
            }
            /// Semantic colour span over `title` or `body`. `start` and `end` are 0-based UTF-16
            /// code unit offsets ready for platform text spans.
            #[boltffi::data]
            #[derive(Clone, Debug, PartialEq, Eq)]
            pub struct LocalNotificationTone {
                pub start: i32,
                pub end: i32,
                pub tone: String,
            }
            /// A bar from 0 to `max`. With `to_ms` set, the host derives `value` from the time.
            /// Without a value, a time or `indeterminate` there is no bar.
            #[boltffi::data]
            #[derive(Clone)]
            pub struct LocalNotificationProgress {
                pub value: Option<i32>,
                pub max: i32,
                pub indeterminate: bool,
                pub from_ms: i64,
                pub to_ms: i64,
                pub segments: Vec<i32>,
                pub segment_tones: Vec<String>,
                pub points: Vec<i32>,
                pub point_tones: Vec<String>,
                pub promoted: bool,
            }
            /// An event button has no route. Its press is stored, and the app stays closed.
            #[boltffi::data]
            #[derive(Clone)]
            pub struct LocalNotificationAction {
                pub id: String,
                pub title: String,
                /// Take the notification down as soon as the press of an event button is stored.
                pub dismiss: bool,
                pub route: Option<String>,
                pub keys: Vec<String>,
                pub values: Vec<String>,
            }
            #[boltffi::data]
            #[derive(Clone)]
            pub struct NotificationPress {
                pub id: String,
                pub action: String,
                pub keys: Vec<String>,
                pub values: Vec<String>,
                pub at_ms: i64,
            }
            #[boltffi::data]
            #[derive(Clone, Copy)]
            pub struct PromotedNotifications {
                pub supported: bool,
                pub allowed: bool,
            }
            /// What the user opened the app with. A push has its message ID as `id`.
            #[boltffi::data]
            #[derive(Clone)]
            pub struct OpenedNotification {
                pub id: String,
                pub push: bool,
                pub action: Option<String>,
                pub route: Option<String>,
                pub keys: Vec<String>,
                pub values: Vec<String>,
                pub at_ms: i64,
            }
            /// One look of a notification, on screen from `from_ms` until just before `end_ms`.
            #[boltffi::data]
            #[derive(Clone)]
            pub struct NotificationFrame {
                pub from_ms: i64,
                pub end_ms: i64,
                pub notice: LocalNotification,
            }
            #[export]
            pub trait PlatformNotifications: Send + Sync {
                fn permission(&self, prompt: bool) -> Result<String, PerigeeHostError>;
                fn channel(
                    &self,
                    id: String,
                    name: String,
                    description: Option<String>,
                    silent: bool,
                ) -> Result<bool, PerigeeHostError>;
                fn post(&self, notice: LocalNotification) -> Result<bool, PerigeeHostError>;
                fn cancel(&self, id: String) -> Result<bool, PerigeeHostError>;
                /// Replaces the whole group. A redraw interval of 0 means never.
                fn schedule_frames(
                    &self,
                    group: String,
                    frames: Vec<NotificationFrame>,
                    redraw_every_ms: i64,
                ) -> Result<bool, PerigeeHostError>;
                fn clear_frames(&self, group: String) -> Result<bool, PerigeeHostError>;
                /// Clears the stored presses before returning them.
                fn drain_events(&self) -> Result<Vec<NotificationPress>, PerigeeHostError>;
                /// Calls `notification_pressed` with the stored count, soon and after each press.
                /// Returns at once, because it runs on the engine thread.
                fn watch_events(&self) -> Result<(), PerigeeHostError>;
                /// Calls `notification_opened` with the latest tap that nobody has taken, and with
                /// each later one. Returns at once, because it runs on the engine thread.
                fn watch_opened(&self) -> Result<(), PerigeeHostError>;
                fn promoted_status(&self) -> Result<PromotedNotifications, PerigeeHostError>;
            }

            /// Presses belong to the process, so every engine in it shares this signal.
            fn signal() -> &'static Arc<EventSignal> {
                static SIGNAL: OnceLock<Arc<EventSignal>> = OnceLock::new();
                SIGNAL.get_or_init(Arc::default)
            }
            /// Wakes the open `watch_events` streams. It only queues, so any thread may call it.
            #[export]
            pub fn notification_pressed(pending: i32) {
                signal().notify(pending.max(0) as u32);
            }
            fn opened() -> &'static Arc<Signal<WatchOpenedResult>> {
                static OPENED: OnceLock<Arc<Signal<WatchOpenedResult>>> = OnceLock::new();
                OPENED.get_or_init(Arc::default)
            }
            /// Returns whether an open `watch_opened` took it. Otherwise the host keeps it for the
            /// next `watch_opened` call. It only queues, so any thread may call it.
            #[export]
            pub fn notification_opened(notification: OpenedNotification) -> bool {
                opened().send(&WatchOpenedResult {
                    id: notification.id,
                    source: if notification.push {
                        WatchOpenedResultSource::Push
                    } else {
                        WatchOpenedResultSource::Local
                    },
                    action: notification.action,
                    route: notification.route,
                    params: (notification.keys.into_iter())
                        .zip(notification.values)
                        .collect(),
                    at_ms: notification.at_ms as f64,
                })
            }

            pub struct HostNotifications(pub Arc<dyn PlatformNotifications>);
            fn host_fault(error: PerigeeHostError) -> ModuleFault {
                match error {
                    PerigeeHostError::Unsupported => {
                        ModuleFault::unsupported("this platform lacks the notification feature")
                    }
                    _ => ModuleFault::unavailable("notifications unavailable"),
                }
            }
            /// Turns the byte positions of a span into UTF-16 offsets. `to` is inclusive.
            fn tone(text: &str, from: i64, to: i64, tone: &str) -> LocalNotificationTone {
                let units = |bytes: i64| {
                    let end = usize::try_from(bytes).unwrap_or_default();
                    text.get(..end).unwrap_or(text).encode_utf16().count() as i32
                };
                LocalNotificationTone {
                    start: units(from - 1),
                    end: units(to),
                    tone: tone.into(),
                }
            }
            fn segment_tone_name(t: PostArgsProgressSegmentTones) -> String {
                match t {
                    PostArgsProgressSegmentTones::None => String::new(),
                    PostArgsProgressSegmentTones::Info => "info".into(),
                    PostArgsProgressSegmentTones::Safe => "safe".into(),
                    PostArgsProgressSegmentTones::Caution => "caution".into(),
                    PostArgsProgressSegmentTones::Danger => "danger".into(),
                }
            }
            fn point_tone_name(t: PostArgsProgressPointTones) -> String {
                match t {
                    PostArgsProgressPointTones::None => String::new(),
                    PostArgsProgressPointTones::Info => "info".into(),
                    PostArgsProgressPointTones::Safe => "safe".into(),
                    PostArgsProgressPointTones::Caution => "caution".into(),
                    PostArgsProgressPointTones::Danger => "danger".into(),
                }
            }
            fn progress(p: PostArgsProgress) -> LocalNotificationProgress {
                let whole = |list: Option<Vec<f64>>| {
                    list.unwrap_or_default()
                        .into_iter()
                        .map(|n| n as i32)
                        .collect()
                };
                LocalNotificationProgress {
                    value: p.value.map(|n| n as i32),
                    max: p.bar_max() as i32,
                    indeterminate: p.indeterminate.unwrap_or_default(),
                    from_ms: p.from_ms.unwrap_or_default() as i64,
                    to_ms: p.to_ms.unwrap_or_default() as i64,
                    segments: whole(p.segments),
                    segment_tones: p
                        .segment_tones
                        .unwrap_or_default()
                        .into_iter()
                        .map(segment_tone_name)
                        .collect(),
                    points: whole(p.points),
                    point_tones: p
                        .point_tones
                        .unwrap_or_default()
                        .into_iter()
                        .map(point_tone_name)
                        .collect(),
                    promoted: p.promoted.unwrap_or_default(),
                }
            }
            fn action(a: PostArgsActions) -> LocalNotificationAction {
                let (keys, values) = a.params.unwrap_or_default().into_iter().unzip();
                LocalNotificationAction {
                    id: a.id,
                    title: a.title,
                    dismiss: a.dismiss.unwrap_or_default(),
                    route: a.route.filter(|_| a.kind == PostArgsActionsKind::Route),
                    keys,
                    values,
                }
            }
            fn local(a: PostArgs) -> LocalNotification {
                let title_tone = a.title_tone.map(|t| {
                    let name = match t.tone {
                        PostArgsTitleToneTone::Info => "info",
                        PostArgsTitleToneTone::Safe => "safe",
                        PostArgsTitleToneTone::Caution => "caution",
                        PostArgsTitleToneTone::Danger => "danger",
                    };
                    tone(&a.title, t.from, t.to, name)
                });
                let body_tone = a.body_tone.map(|t| {
                    let name = match t.tone {
                        PostArgsBodyToneTone::Info => "info",
                        PostArgsBodyToneTone::Safe => "safe",
                        PostArgsBodyToneTone::Caution => "caution",
                        PostArgsBodyToneTone::Danger => "danger",
                    };
                    tone(&a.body, t.from, t.to, name)
                });
                let (keys, values) = a.params.unwrap_or_default().into_iter().unzip();
                LocalNotification {
                    id: a.id,
                    channel: a.channel,
                    title: a.title,
                    body: a.body,
                    title_tone,
                    body_tone,
                    at_ms: a.at_ms.unwrap_or_default() as i64,
                    route: a.route.unwrap_or_default(),
                    keys,
                    values,
                    big_text: a.big_text,
                    lines: a.lines.unwrap_or_default(),
                    sub_text: a.sub_text,
                    short_text: a.short_text,
                    countdown_to_ms: a.countdown_to_ms.map(|n| n as i64),
                    ongoing: a.ongoing.unwrap_or_default(),
                    only_alert_once: a.only_alert_once.unwrap_or_default(),
                    auto_cancel: a.auto_cancel.unwrap_or(true),
                    timeout_ms: a.timeout_ms.unwrap_or_default() as i64,
                    progress: a.progress.map(progress),
                    actions: a.actions.into_iter().flatten().map(action).collect(),
                }
            }
            impl Notifications for HostNotifications {
                fn permission(&self, prompt: bool) -> Result<String, ModuleFault> {
                    self.0.permission(prompt).map_err(host_fault)
                }
                fn channel(&self, a: ChannelArgs) -> Result<bool, ModuleFault> {
                    self.0
                        .channel(a.id, a.name, a.description, a.silent.unwrap_or_default())
                        .map_err(host_fault)
                }
                fn post(&self, a: PostArgs) -> Result<bool, ModuleFault> {
                    self.0.post(local(a)).map_err(host_fault)
                }
                fn cancel(&self, id: String) -> Result<bool, ModuleFault> {
                    self.0.cancel(id).map_err(host_fault)
                }
                fn schedule_frames(&self, set: FrameSet) -> Result<bool, ModuleFault> {
                    let frames = set
                        .frames
                        .into_iter()
                        .map(|frame: Frame| NotificationFrame {
                            from_ms: frame.from_ms as i64,
                            end_ms: frame.end_ms as i64,
                            notice: local(frame.notice),
                        });
                    let redraw_every_ms = set.redraw_every_ms.unwrap_or_default() as i64;
                    self.0
                        .schedule_frames(set.group, frames.collect(), redraw_every_ms)
                        .map_err(host_fault)
                }
                fn clear_frames(&self, group: String) -> Result<bool, ModuleFault> {
                    self.0.clear_frames(group).map_err(host_fault)
                }
                fn drain_events(&self) -> Result<DrainEventsResult, ModuleFault> {
                    let presses = self.0.drain_events().map_err(host_fault)?;
                    Ok(presses
                        .into_iter()
                        .map(|p| DrainEventsResultItem {
                            id: p.id,
                            action: p.action,
                            params: p.keys.into_iter().zip(p.values).collect(),
                            at_ms: p.at_ms as f64,
                        })
                        .collect())
                }
                fn promoted_status(&self) -> Result<PromotedStatusResult, ModuleFault> {
                    let status = self.0.promoted_status().map_err(host_fault)?;
                    Ok(PromotedStatusResult {
                        supported: status.supported,
                        allowed: status.allowed,
                    })
                }
                fn signal(&self) -> Arc<EventSignal> {
                    signal().clone()
                }
                fn watch_events(&self) -> Result<(), ModuleFault> {
                    self.0.watch_events().map_err(host_fault)
                }
                fn opened(&self) -> Arc<Signal<WatchOpenedResult>> {
                    opened().clone()
                }
                fn watch_opened(&self) -> Result<(), ModuleFault> {
                    self.0.watch_opened().map_err(host_fault)
                }
            }
        }
    };
}

/// Push messages for `@perigee/notifications`, from FCM or APNs.
#[macro_export]
macro_rules! platform_push {
    () => {
        pub mod platform_push {
            use perigee_ffi::{PerigeeHostError, export};
            use perigee_plugin_notifications::{
                Push, PushService, PushSignals, PushToken,
                modules::notifications::{DrainMessagesResult, DrainMessagesResultItem},
            };
            use perigee_types::ModuleFault;
            use std::sync::{Arc, OnceLock};

            /// `keys` and `values` are the pairs of the message's data.
            #[boltffi::data]
            #[derive(Clone)]
            pub struct PlatformPushMessage {
                pub id: String,
                pub title: Option<String>,
                pub body: Option<String>,
                pub keys: Vec<String>,
                pub values: Vec<String>,
                pub at_ms: i64,
            }
            #[export]
            pub trait PlatformPush: Send + Sync {
                /// None if push isn't set up. May wait for the registration.
                fn token(&self) -> Result<Option<String>, PerigeeHostError>;
                /// Calls `push_token_changed` with the current token once there is one, and with
                /// each new one. Returns at once, because it runs on the engine thread.
                fn watch_token(&self) -> Result<(), PerigeeHostError>;
                /// Clears the stored messages before returning them.
                fn drain_messages(&self) -> Result<Vec<PlatformPushMessage>, PerigeeHostError>;
                /// Calls `push_message_stored` with the stored count if some wait, and after each
                /// new one while the app is visible. Returns at once, like `watch_token`.
                fn watch_messages(&self) -> Result<(), PerigeeHostError>;
            }

            /// Messages belong to the process, so every engine in it shares these signals.
            fn signals() -> &'static Arc<PushSignals> {
                static SIGNALS: OnceLock<Arc<PushSignals>> = OnceLock::new();
                SIGNALS.get_or_init(Arc::default)
            }
            fn push_token(token: String) -> PushToken {
                PushToken {
                    token,
                    service: if cfg!(target_os = "android") {
                        PushService::Fcm
                    } else {
                        PushService::Apns
                    },
                }
            }
            /// It only queues, so any thread may call it.
            #[export]
            pub fn push_token_changed(token: String) {
                signals().token(push_token(token));
            }
            /// Returns whether an open `watch_messages` heard it. Otherwise the host starts a job.
            /// It only queues, so any thread may call it.
            #[export]
            pub fn push_message_stored(pending: i32) -> bool {
                signals().messages(pending.max(0) as u32)
            }

            pub struct HostPush(pub Arc<dyn PlatformPush>);
            fn host_fault(_: PerigeeHostError) -> ModuleFault {
                ModuleFault::unavailable("push unavailable")
            }
            impl Push for HostPush {
                fn token(&self) -> Result<Option<PushToken>, ModuleFault> {
                    Ok(self.0.token().map_err(host_fault)?.map(push_token))
                }
                fn watch_token(&self) -> Result<(), ModuleFault> {
                    self.0.watch_token().map_err(host_fault)
                }
                fn drain_messages(&self) -> Result<DrainMessagesResult, ModuleFault> {
                    let messages = self.0.drain_messages().map_err(host_fault)?;
                    Ok(messages
                        .into_iter()
                        .map(|message| DrainMessagesResultItem {
                            id: message.id,
                            title: message.title,
                            body: message.body,
                            data: message.keys.into_iter().zip(message.values).collect(),
                            at_ms: message.at_ms as f64,
                        })
                        .collect())
                }
                fn watch_messages(&self) -> Result<(), ModuleFault> {
                    self.0.watch_messages().map_err(host_fault)
                }
                fn signals(&self) -> Arc<PushSignals> {
                    signals().clone()
                }
            }
        }
    };
}

/// Select OS scheduling and a renderer-free job runner in the app bridge.
#[macro_export]
macro_rules! platform_background {
    () => {
        pub mod platform_background {
            use perigee_core::{
                BatchSink, EngineBuilder, GrantSet, HeadlessId, HeadlessRequest, MountEvent,
                MountId, Observer, SinkError, SystemClock,
            };
            use perigee_ffi::{PerigeeHostError, export};
            use perigee_plugin_background::{
                BackgroundPlugin, Outcome, Scheduler,
                modules::background::{ListResult, ListResultItem, RegisterArgs},
                valid_name,
            };
            use perigee_types::{
                Clock, Env, Fault, ModuleFault, Value,
                error::Diagnostic,
                text::{MeasureError, TextMetrics, TextPort, TextRequest},
                wire::Target,
            };
            use std::{
                sync::{Arc, OnceLock, mpsc::RecvTimeoutError},
                time::Duration,
            };

            #[boltffi::data]
            #[derive(Clone)]
            pub struct ScheduledJob {
                pub id: String,
                pub handler: String,
                pub input: String,
                pub network: bool,
                pub interval_ms: i64,
                pub delay_ms: i64,
            }
            #[boltffi::data]
            #[derive(Clone)]
            pub struct JobRecord {
                pub id: String,
                pub handler: String,
                pub network: bool,
                pub interval_ms: i64,
                pub last_ms: i64,
                pub result: String,
                pub error: String,
                pub scheduled: bool,
            }
            #[boltffi::data]
            #[derive(Clone)]
            pub struct JobOutcome {
                pub result: String,
                pub error: String,
                /// Why the engine refused or stopped the job, up to 1 KiB. Script errors can quote
                /// what the script handled, so it is for the host's private log only.
                pub detail: String,
            }
            impl From<Outcome> for JobOutcome {
                fn from(o: Outcome) -> Self {
                    Self {
                        result: o.result.into(),
                        error: o.error.into(),
                        detail: String::new(),
                    }
                }
            }
            #[export]
            pub trait PlatformBackground: Send + Sync {
                fn schedule(&self, job: ScheduledJob) -> Result<bool, PerigeeHostError>;
                fn cancel(&self, id: String) -> Result<bool, PerigeeHostError>;
                fn records(&self) -> Result<Vec<JobRecord>, PerigeeHostError>;
            }
            #[export]
            pub trait PlatformJobControl: Send + Sync {
                fn stopped(&self) -> Result<bool, PerigeeHostError>;
            }
            pub struct HostScheduler(pub Arc<dyn PlatformBackground>);
            fn unavailable(_: PerigeeHostError) -> ModuleFault {
                ModuleFault::unavailable("scheduler unavailable")
            }
            impl Scheduler for HostScheduler {
                fn register(&self, a: RegisterArgs) -> Result<bool, ModuleFault> {
                    self.0
                        .schedule(ScheduledJob {
                            id: a.id,
                            handler: a.handler,
                            input: a.input.unwrap_or_default(),
                            network: a.network.unwrap_or_default(),
                            interval_ms: a.interval_ms.unwrap_or_default() as i64,
                            delay_ms: a.delay_ms.unwrap_or_default() as i64,
                        })
                        .map_err(unavailable)
                }
                fn cancel(&self, id: String) -> Result<bool, ModuleFault> {
                    self.0.cancel(id).map_err(unavailable)
                }
                fn list(&self) -> Result<ListResult, ModuleFault> {
                    let records = self.0.records().map_err(unavailable)?;
                    if records.len() > 8 {
                        return Err(ModuleFault::limit("job records"));
                    }
                    Ok(records
                        .into_iter()
                        .map(|r| ListResultItem {
                            id: r.id,
                            handler: r.handler,
                            network: r.network,
                            interval_ms: r.interval_ms as f64,
                            last_ms: r.last_ms as f64,
                            result: r.result,
                            error: r.error,
                            scheduled: r.scheduled,
                        })
                        .collect())
                }
            }

            /// Keeps the message that plugins don't get.
            #[derive(Default)]
            struct Failure(OnceLock<String>);
            impl Observer for Failure {
                fn notify(&self, _: MountId, _: MountEvent) {}
                fn headless_failed(&self, _: HeadlessId, _: Fault, diagnostic: Diagnostic) {
                    let _ = self.0.set(diagnostic.message().to_owned());
                }
            }
            struct NoUi;
            impl BatchSink for NoUi {
                fn deliver(&self, _: Target, _: Vec<u8>) -> Result<(), SinkError> {
                    Err(SinkError)
                }
            }
            impl TextPort for NoUi {
                fn measure(&self, _: &TextRequest) -> Result<TextMetrics, MeasureError> {
                    Err(MeasureError::Unavailable)
                }
            }

            /// Called on an OS worker. The app supplies a fresh builder without a renderer
            /// and the grants still authorized for this handler. Stop and join before returning.
            pub fn run(
                builder: EngineBuilder,
                job: ScheduledJob,
                hash: &str,
                grants: GrantSet,
                deadline_ms: u64,
                control: &dyn PlatformJobControl,
            ) -> JobOutcome {
                let stopped = || control.stopped().unwrap_or(true);
                if !valid_name(&job.id)
                    || !valid_name(&job.handler)
                    || job.input.len() > 4096
                    || !(1..=300_000).contains(&deadline_ms)
                {
                    return Outcome::failure("invalid_argument").into();
                }
                if stopped() {
                    return Outcome::retry("cancelled").into();
                }
                let clock = Arc::new(SystemClock::new());
                let failure = Arc::new(Failure::default());
                let (plugin, rx) = BackgroundPlugin::invocation();
                let Ok(engine) = builder
                    .plugin(plugin)
                    .text_port(Arc::new(NoUi))
                    .observer(failure.clone())
                    .batch_sink(Arc::new(NoUi))
                    .clock(clock.clone())
                    .build()
                else {
                    return Outcome::failure("configuration").into();
                };
                let Ok(bundle) = engine.handle().load_bundle(&Default::default()) else {
                    return Outcome::failure("bundle").into();
                };
                if bundle.hash().to_string() != hash {
                    return Outcome::failure("incompatible").into();
                }
                let input = Value::record([
                    ("id", Value::Str(job.id)),
                    ("handler", Value::Str(job.handler)),
                    ("input", Value::Str(job.input)),
                ]);
                let req = HeadlessRequest::new(bundle, Env::default())
                    .input(input)
                    .grants(grants)
                    .deadline_ms(deadline_ms);
                if stopped() {
                    return Outcome::retry("cancelled").into();
                }
                let Ok(id) = engine.handle().start_headless(req) else {
                    return Outcome::retry("busy").into();
                };
                let Ok(running) = engine.spawn() else {
                    return Outcome::retry("unavailable").into();
                };
                let outcome = loop {
                    if stopped() {
                        break Outcome::retry("cancelled");
                    }
                    let left = deadline_ms.saturating_sub(clock.monotonic_ms());
                    if left == 0 {
                        break Outcome::failure("deadline");
                    }
                    match rx.recv_timeout(Duration::from_millis(left.min(100))) {
                        Ok(o) => break o,
                        Err(RecvTimeoutError::Timeout) => continue,
                        Err(RecvTimeoutError::Disconnected) => break Outcome::failure("engine"),
                    }
                };
                // Read before the cleanup below, which may cancel the context itself.
                let detail = failure.0.get().cloned().unwrap_or_default();
                if outcome.error == "cancelled" || outcome.error == "deadline" {
                    let _ = running.handle.cancel_headless(id);
                } else {
                    let _ = running.handle.dispose_headless(id);
                }
                running.handle.stop();
                if running.thread.join().is_err() {
                    return Outcome::failure("engine").into();
                }
                JobOutcome {
                    detail,
                    ..outcome.into()
                }
            }
        }
    };
}

/// Select one app-owned Do Not Disturb rule in the app bridge.
#[macro_export]
macro_rules! platform_dnd {
    () => {
        pub mod platform_dnd {
            use perigee_ffi::{PerigeeHostError, export};
            use perigee_plugin_dnd::{
                DndActions,
                modules::dnd::{SetRuleArgs, StatusResult},
            };
            use perigee_types::ModuleFault;
            use std::sync::Arc;

            #[boltffi::data]
            #[derive(Clone, Copy)]
            pub struct PlatformDndStatus {
                pub supported: bool,
                pub granted: bool,
            }
            /// `to_ms` is excluded. Windows may overlap and come in any order.
            #[boltffi::data]
            #[derive(Clone)]
            pub struct PlatformDndWindow {
                pub from_ms: i64,
                pub to_ms: i64,
                pub label: String,
            }
            /// A host without support only needs a working `status`.
            #[export]
            pub trait PlatformDnd: Send + Sync {
                fn status(&self) -> Result<PlatformDndStatus, PerigeeHostError>;
                fn open_access_settings(&self) -> Result<bool, PerigeeHostError>;
                fn set_rule(
                    &self,
                    name: String,
                    trigger_description: String,
                    windows: Vec<PlatformDndWindow>,
                ) -> Result<bool, PerigeeHostError>;
                fn remove_rule(&self) -> Result<bool, PerigeeHostError>;
            }

            pub struct HostDnd(pub Arc<dyn PlatformDnd>);
            fn unavailable(_: PerigeeHostError) -> ModuleFault {
                ModuleFault::unavailable("Do Not Disturb unavailable")
            }
            impl DndActions for HostDnd {
                fn status(&self) -> Result<StatusResult, ModuleFault> {
                    let status = self.0.status().map_err(unavailable)?;
                    Ok(StatusResult {
                        supported: status.supported,
                        granted: status.granted,
                    })
                }
                fn open_access_settings(&self) -> Result<bool, ModuleFault> {
                    self.0.open_access_settings().map_err(unavailable)
                }
                fn set_rule(&self, a: SetRuleArgs) -> Result<bool, ModuleFault> {
                    let windows = a
                        .windows
                        .into_iter()
                        .map(|w| PlatformDndWindow {
                            from_ms: w.from_ms as i64,
                            to_ms: w.to_ms as i64,
                            label: w.label,
                        })
                        .collect();
                    self.0
                        .set_rule(a.name, a.trigger_description, windows)
                        .map_err(unavailable)
                }
                fn remove_rule(&self) -> Result<bool, ModuleFault> {
                    self.0.remove_rule().map_err(unavailable)
                }
            }
        }
    };
}

/// Select one app-owned device calendar in the app bridge.
#[macro_export]
macro_rules! platform_calendar {
    () => {
        pub mod platform_calendar {
            use perigee_ffi::{PerigeeHostError, export};
            use perigee_plugin_calendar::{
                CalendarActions,
                modules::calendar::{RequestResult, StatusResult, SyncArgs, SyncResult},
            };
            use perigee_types::ModuleFault;
            use std::sync::Arc;

            /// `end_ms` is excluded. An all-day event starts and ends at midnight UTC.
            #[boltffi::data]
            #[derive(Clone)]
            pub struct PlatformCalendarEvent {
                pub key: String,
                pub title: String,
                pub start_ms: i64,
                pub end_ms: i64,
                pub all_day: bool,
                pub location: Option<String>,
                pub description: Option<String>,
            }
            #[boltffi::data]
            #[derive(Clone, Copy)]
            pub struct PlatformCalendarChanges {
                pub inserted: i32,
                pub updated: i32,
                pub deleted: i32,
                pub unchanged: i32,
            }
            /// A host without support only needs a `status` of `unsupported`.
            #[export]
            pub trait PlatformCalendar: Send + Sync {
                /// `granted`, `denied`, `undetermined` or `unsupported`.
                fn status(&self) -> Result<String, PerigeeHostError>;
                /// `granted` or `denied`.
                fn request(&self) -> Result<String, PerigeeHostError>;
                fn sync(
                    &self,
                    name: String,
                    color: Option<String>,
                    time_zone: String,
                    from_ms: i64,
                    events: Vec<PlatformCalendarEvent>,
                ) -> Result<PlatformCalendarChanges, PerigeeHostError>;
                fn remove(&self) -> Result<bool, PerigeeHostError>;
            }

            pub struct HostCalendar(pub Arc<dyn PlatformCalendar>);
            fn unavailable(_: PerigeeHostError) -> ModuleFault {
                ModuleFault::unavailable("calendar unavailable")
            }
            impl CalendarActions for HostCalendar {
                fn status(&self) -> Result<StatusResult, ModuleFault> {
                    match &*self.0.status().map_err(unavailable)? {
                        "granted" => Ok(StatusResult::Granted),
                        "denied" => Ok(StatusResult::Denied),
                        "undetermined" => Ok(StatusResult::Undetermined),
                        "unsupported" => Ok(StatusResult::Unsupported),
                        _ => Err(ModuleFault::internal("unknown calendar status")),
                    }
                }
                fn request(&self) -> Result<RequestResult, ModuleFault> {
                    match &*self.0.request().map_err(unavailable)? {
                        "granted" => Ok(RequestResult::Granted),
                        "denied" => Ok(RequestResult::Denied),
                        _ => Err(ModuleFault::internal("unknown calendar answer")),
                    }
                }
                fn sync(&self, a: SyncArgs) -> Result<SyncResult, ModuleFault> {
                    let events = a
                        .events
                        .into_iter()
                        .map(|e| PlatformCalendarEvent {
                            key: e.key,
                            title: e.title,
                            start_ms: e.start_ms as i64,
                            end_ms: e.end_ms as i64,
                            all_day: e.all_day.unwrap_or_default(),
                            location: e.location,
                            description: e.description,
                        })
                        .collect();
                    let changes = self
                        .0
                        .sync(a.name, a.color, a.time_zone, a.from_ms as i64, events)
                        .map_err(unavailable)?;
                    Ok(SyncResult {
                        inserted: changes.inserted.into(),
                        updated: changes.updated.into(),
                        deleted: changes.deleted.into(),
                        unchanged: changes.unchanged.into(),
                    })
                }
                fn remove(&self) -> Result<bool, ModuleFault> {
                    self.0.remove().map_err(unavailable)
                }
            }
        }
    };
}

/// Lets the native host write into the app's `LogBook`.
#[macro_export]
macro_rules! platform_logs {
    () => {
        pub mod platform_logs {
            use perigee_ffi::export;
            use perigee_plugin_logs::{Level, LogBook};
            use std::sync::OnceLock;

            static BOOK: OnceLock<LogBook> = OnceLock::new();

            #[boltffi::data]
            #[derive(Clone, Copy, Debug, PartialEq, Eq)]
            pub enum HostLogLevel {
                Error,
                Warn,
                Info,
                Debug,
                Trace,
            }

            /// Lines belong to the process, so every engine in it shares the first book.
            pub fn connect(book: LogBook) {
                let _ = BOOK.set(book);
            }

            /// Stores one line, or nothing before `connect` and for a target that the book doesn't
            /// allow. Any thread may call it. Within a callback of a module, the line belongs to
            /// the call that led there.
            #[export]
            pub fn host_log(level: HostLogLevel, target: String, message: String) {
                let level = match level {
                    HostLogLevel::Error => Level::ERROR,
                    HostLogLevel::Warn => Level::WARN,
                    HostLogLevel::Info => Level::INFO,
                    HostLogLevel::Debug => Level::DEBUG,
                    HostLogLevel::Trace => Level::TRACE,
                };
                if let Some(book) = BOOK.get() {
                    book.write(level, &target, &message);
                }
            }
        }
    };
}

/// Lets the native host add its frames to the app's `Insights`, and save them.
#[macro_export]
macro_rules! platform_insights {
    () => {
        pub mod platform_insights {
            use perigee_ffi::export;
            use perigee_plugin_insights::Insights;
            use std::sync::OnceLock;

            static INSIGHTS: OnceLock<Insights> = OnceLock::new();

            /// Measurements belong to the process, so every engine in it shares the first ones.
            pub fn connect(insights: Insights) {
                let _ = INSIGHTS.set(insights);
            }

            /// Whether this run was picked for details. Costly watching belongs only there.
            #[export]
            pub fn insights_detailed() -> bool {
                (INSIGHTS.get()).is_some_and(|it| it.is_enabled() && it.is_detailed())
            }

            /// Adds what frames took in microseconds, and how many refreshes passed without a new
            /// frame because one was late. Any thread may call it.
            #[export]
            pub fn record_frames(durations_us: Vec<i32>, missed: i32) {
                if let Some(insights) = INSIGHTS.get() {
                    let durations: Vec<u64> = (durations_us.into_iter())
                        .map(|us| u64::try_from(us).unwrap_or(0))
                        .collect();
                    insights.record_frames(&durations, u64::try_from(missed).unwrap_or(0));
                }
            }

            /// Writes the current report. For when the app leaves the screen, and not on the main
            /// thread.
            #[export]
            pub fn save_insights() {
                if let Some(insights) = INSIGHTS.get() {
                    // The next save tries again.
                    let _ = insights.save();
                }
            }
        }
    };
}
