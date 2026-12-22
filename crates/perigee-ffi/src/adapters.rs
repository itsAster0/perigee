//! These macros expand only in an app bridge, the one layer that can link
//! plugins and FFI together. Each adapter can be selected independently.

/// Export system actions and adapt the same callbacks for file export.
#[macro_export]
macro_rules! platform_system {
    () => {
        pub mod platform_system {
            use perigee_ffi::{PerigeeHostError, export};
            use perigee_plugin_system::{
                DeviceOwnerAuthStatus, HapticKind, SavedCredential, SystemActionError,
                SystemActions,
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

                fn share(
                    &self,
                    files: Vec<PlatformFile>,
                    text: Option<String>,
                    title: Option<String>,
                ) -> Result<bool, PerigeeHostError>;

                fn open_url(&self, url: String, in_app: bool) -> Result<bool, PerigeeHostError>;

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
                HttpTransportError as Error, PlatformHttpHead, TransportRequest,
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

/// Local notifications selected by the app bridge.
#[macro_export]
macro_rules! platform_notifications {
    () => {
        pub mod platform_notifications {
            use perigee_ffi::{PerigeeHostError, export};
            use perigee_plugin_notifications::{
                Notifications,
                modules::notifications::{ChannelArgs, PostArgs},
            };
            use perigee_types::ModuleFault;
            use std::sync::Arc;

            #[boltffi::data]
            #[derive(Clone)]
            pub struct LocalNotification {
                pub id: String,
                pub channel: String,
                pub title: String,
                pub body: String,
                pub at_ms: i64,
                pub route: String,
                pub keys: Vec<String>,
                pub values: Vec<String>,
            }
            #[export]
            pub trait PlatformNotifications: Send + Sync {
                fn permission(&self, prompt: bool) -> Result<String, PerigeeHostError>;
                fn channel(&self, id: String, name: String) -> Result<bool, PerigeeHostError>;
                fn post(&self, notice: LocalNotification) -> Result<bool, PerigeeHostError>;
                fn cancel(&self, id: String) -> Result<bool, PerigeeHostError>;
            }
            pub struct HostNotifications(pub Arc<dyn PlatformNotifications>);
            fn unavailable(_: PerigeeHostError) -> ModuleFault {
                ModuleFault::unavailable("notifications unavailable")
            }
            impl Notifications for HostNotifications {
                fn permission(&self, prompt: bool) -> Result<String, ModuleFault> {
                    self.0.permission(prompt).map_err(unavailable)
                }
                fn channel(&self, a: ChannelArgs) -> Result<bool, ModuleFault> {
                    self.0.channel(a.id, a.name).map_err(unavailable)
                }
                fn post(&self, a: PostArgs) -> Result<bool, ModuleFault> {
                    let (keys, values) = a.params.unwrap_or_default().into_iter().unzip();
                    self.0
                        .post(LocalNotification {
                            id: a.id,
                            channel: a.channel,
                            title: a.title,
                            body: a.body,
                            at_ms: a.at_ms.unwrap_or_default() as i64,
                            route: a.route.unwrap_or_default(),
                            keys,
                            values,
                        })
                        .map_err(unavailable)
                }
                fn cancel(&self, id: String) -> Result<bool, ModuleFault> {
                    self.0.cancel(id).map_err(unavailable)
                }
            }
        }
    };
}
