//! Pluggable OS system action traits (`SystemActions`), callback adapter, and headless
//! [`MockSystemActions`] for deterministic tests.

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use perigee_sdk::{CancelFlag, ResolvedFile};

/// Semantic haptic feedback cue triggered by `@perigee/system` `haptic`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HapticKind {
    Tick,
    ToggleOn,
    ToggleOff,
    Confirm,
    Reject,
    Threshold,
    LongPress,
    Open,
}

/// App-owned OS settings page opened by `@perigee/system` `open_app_settings`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AppSettingsPage {
    #[default]
    Details,
    Notifications,
    PromotedNotifications,
}

impl AppSettingsPage {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Details => "details",
            Self::Notifications => "notifications",
            Self::PromotedNotifications => "promoted_notifications",
        }
    }
}

/// Structured outcome of a device-owner authentication prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceOwnerAuthStatus {
    /// The user authenticated with biometrics or device credentials.
    Passed,
    /// The user cancelled or dismissed the authentication prompt.
    Cancelled,
    /// The device has no screen lock / passcode configured.
    NoLock,
    /// Device-owner authentication is unsupported or unavailable on this host.
    Unavailable,
}

/// A username/password credential returned by [`SystemActions::pick_credentials`].
///
/// `Debug` redacts `password` so secrets never leak into logs or panic output.
#[derive(Clone, PartialEq, Eq)]
pub struct SavedCredential {
    pub username: String,
    pub password: String,
}

impl fmt::Debug for SavedCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SavedCredential")
            .field("username", &self.username)
            .field("password", &"<redacted>")
            .finish()
    }
}

/// Share payload passed to [`SystemActions::share`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShareRequest {
    pub files: Vec<ResolvedFile>,
    pub text: Option<String>,
    pub title: Option<String>,
}

/// Errors returned by [`SystemActions`] implementations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SystemActionError {
    Unavailable(String),
    Cancelled,
    Failed(String),
}

impl fmt::Display for SystemActionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(msg) => write!(f, "system action unavailable: {msg}"),
            Self::Cancelled => f.write_str("system action cancelled"),
            Self::Failed(msg) => write!(f, "system action failed: {msg}"),
        }
    }
}

impl std::error::Error for SystemActionError {}

/// Pluggable host backend for `@perigee/system` (`open_file`, `share`, `open_url`).
pub trait SystemActions: Send + Sync {
    fn open_file(
        &self,
        file: &ResolvedFile,
        cancel: &CancelFlag,
    ) -> Result<bool, SystemActionError>;

    fn share(&self, request: &ShareRequest, cancel: &CancelFlag)
    -> Result<bool, SystemActionError>;

    fn open_url(
        &self,
        url: &str,
        in_app: bool,
        cancel: &CancelFlag,
    ) -> Result<bool, SystemActionError>;

    /// Triggers a semantic platform haptic cue. Default no-op returns `false`.
    fn haptic(&self, _kind: HapticKind) -> bool {
        false
    }

    /// Prompts for biometric / device-credential verification. Default returns `Unavailable`.
    fn confirm_device_owner(
        &self,
        _reason: &str,
        _cancel: &CancelFlag,
    ) -> Result<bool, SystemActionError> {
        Err(SystemActionError::Unavailable(
            "device owner authentication not configured".to_owned(),
        ))
    }

    /// Prompts for biometric / device-credential verification with a structured outcome
    /// distinguishing user cancellation from a device with no screen lock configured.
    fn confirm_device_owner_status(
        &self,
        reason: &str,
        cancel: &CancelFlag,
    ) -> Result<DeviceOwnerAuthStatus, SystemActionError> {
        match self.confirm_device_owner(reason, cancel) {
            Ok(true) => Ok(DeviceOwnerAuthStatus::Passed),
            Ok(false) => Ok(DeviceOwnerAuthStatus::Cancelled),
            Err(SystemActionError::Cancelled) => Ok(DeviceOwnerAuthStatus::Cancelled),
            Err(SystemActionError::Unavailable(_)) => Ok(DeviceOwnerAuthStatus::Unavailable),
            Err(other) => Err(other),
        }
    }

    /// Offers to save credentials into the platform password manager. Default returns `Ok(false)`.
    fn save_credentials(
        &self,
        _username: &str,
        _password: &str,
        _cancel: &CancelFlag,
    ) -> Result<bool, SystemActionError> {
        Ok(false)
    }

    /// Prompts the platform password manager to pick a saved credential pair. Default returns `Ok(None)`.
    fn pick_credentials(
        &self,
        _domain: Option<&str>,
        _cancel: &CancelFlag,
    ) -> Result<Option<SavedCredential>, SystemActionError> {
        Ok(None)
    }

    /// Copies plain UTF-8 text to the OS clipboard. Default returns `Unavailable`.
    fn copy_text(
        &self,
        _text: &str,
        _label: Option<&str>,
        _sensitive: bool,
        _cancel: &CancelFlag,
    ) -> Result<bool, SystemActionError> {
        Err(SystemActionError::Unavailable(
            "system clipboard write handler not configured".to_owned(),
        ))
    }

    /// Reads plain text from the OS clipboard, or `None` when it holds none. The OS may show the
    /// user every read, so read only when called and never keep the result. Default returns
    /// `Unavailable`, which scripts see as `nil`.
    fn read_text(&self, _cancel: &CancelFlag) -> Result<Option<String>, SystemActionError> {
        Err(SystemActionError::Unavailable(
            "system clipboard read handler not configured".to_owned(),
        ))
    }

    /// Sends a stored file to the OS print dialog. Default returns `Ok(false)` when printing is
    /// unavailable.
    fn print_file(
        &self,
        _file: &ResolvedFile,
        _cancel: &CancelFlag,
    ) -> Result<bool, SystemActionError> {
        Ok(false)
    }

    /// Opens one of this app's own OS settings pages (`details`, `notifications`, or
    /// `promoted_notifications`), falling back to `details` when a narrower page isn't available.
    fn open_app_settings(
        &self,
        _page: AppSettingsPage,
        _cancel: &CancelFlag,
    ) -> Result<bool, SystemActionError> {
        Err(SystemActionError::Unavailable(
            "system open_app_settings handler not configured".to_owned(),
        ))
    }
}

/// Default fallback returning [`SystemActionError::Unavailable`] when no host handler is attached.
#[derive(Clone, Copy, Debug, Default)]
pub struct UnavailableSystemActions;

impl SystemActions for UnavailableSystemActions {
    fn open_file(
        &self,
        _file: &ResolvedFile,
        _cancel: &CancelFlag,
    ) -> Result<bool, SystemActionError> {
        Err(SystemActionError::Unavailable(
            "system open_file handler not configured".to_owned(),
        ))
    }

    fn share(
        &self,
        _request: &ShareRequest,
        _cancel: &CancelFlag,
    ) -> Result<bool, SystemActionError> {
        Err(SystemActionError::Unavailable(
            "system share handler not configured".to_owned(),
        ))
    }

    fn open_url(
        &self,
        _url: &str,
        _in_app: bool,
        _cancel: &CancelFlag,
    ) -> Result<bool, SystemActionError> {
        Err(SystemActionError::Unavailable(
            "system open_url handler not configured".to_owned(),
        ))
    }
}

type OpenFileFn =
    dyn Fn(&ResolvedFile, &CancelFlag) -> Result<bool, SystemActionError> + Send + Sync;
type ShareFn = dyn Fn(&ShareRequest, &CancelFlag) -> Result<bool, SystemActionError> + Send + Sync;
type OpenUrlFn = dyn Fn(&str, bool, &CancelFlag) -> Result<bool, SystemActionError> + Send + Sync;

/// Closure-based [`SystemActions`] adapter for wiring Android/iOS native bridges cleanly.
pub struct CallbackSystemActions {
    open_file: Arc<OpenFileFn>,
    share: Arc<ShareFn>,
    open_url: Arc<OpenUrlFn>,
    print_file: Option<Arc<OpenFileFn>>,
}

impl CallbackSystemActions {
    pub fn new<FO, FS, FU>(open_file: FO, share: FS, open_url: FU) -> Self
    where
        FO: Fn(&ResolvedFile, &CancelFlag) -> Result<bool, SystemActionError>
            + Send
            + Sync
            + 'static,
        FS: Fn(&ShareRequest, &CancelFlag) -> Result<bool, SystemActionError>
            + Send
            + Sync
            + 'static,
        FU: Fn(&str, bool, &CancelFlag) -> Result<bool, SystemActionError> + Send + Sync + 'static,
    {
        Self {
            open_file: Arc::new(open_file),
            share: Arc::new(share),
            open_url: Arc::new(open_url),
            print_file: None,
        }
    }

    pub fn with_print_file<FP>(mut self, print_file: FP) -> Self
    where
        FP: Fn(&ResolvedFile, &CancelFlag) -> Result<bool, SystemActionError>
            + Send
            + Sync
            + 'static,
    {
        self.print_file = Some(Arc::new(print_file));
        self
    }
}

impl SystemActions for CallbackSystemActions {
    fn open_file(
        &self,
        file: &ResolvedFile,
        cancel: &CancelFlag,
    ) -> Result<bool, SystemActionError> {
        (self.open_file)(file, cancel)
    }

    fn share(
        &self,
        request: &ShareRequest,
        cancel: &CancelFlag,
    ) -> Result<bool, SystemActionError> {
        (self.share)(request, cancel)
    }

    fn open_url(
        &self,
        url: &str,
        in_app: bool,
        cancel: &CancelFlag,
    ) -> Result<bool, SystemActionError> {
        (self.open_url)(url, in_app, cancel)
    }

    fn print_file(
        &self,
        file: &ResolvedFile,
        cancel: &CancelFlag,
    ) -> Result<bool, SystemActionError> {
        match &self.print_file {
            Some(handler) => handler(file, cancel),
            None => Ok(false),
        }
    }
}

/// Recorded calls made against [`MockSystemActions`] in headless tests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordedSystemCall {
    OpenFile {
        id: String,
        name: String,
        mime_type: String,
    },
    Share {
        file_ids: Vec<String>,
        text: Option<String>,
        title: Option<String>,
    },
    OpenUrl {
        url: String,
        in_app: bool,
    },
    Haptic {
        kind: HapticKind,
    },
    ConfirmDeviceOwner {
        reason: String,
    },
    SaveCredentials {
        username: String,
    },
    PickCredentials {
        domain: Option<String>,
    },
    CopyText {
        label: Option<String>,
        byte_len: usize,
        sensitive: bool,
    },
    ReadText,
    PrintFile {
        id: String,
        name: String,
        mime_type: String,
    },
    OpenAppSettings {
        page: AppSettingsPage,
    },
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Deterministic in-memory [`SystemActions`] stub for headless `perigee test` and unit tests.
pub struct MockSystemActions {
    open_file_result: Mutex<bool>,
    share_result: Mutex<bool>,
    open_url_result: Mutex<bool>,
    open_app_settings_result: Mutex<bool>,
    print_file_result: Mutex<bool>,
    auth_status: Mutex<DeviceOwnerAuthStatus>,
    saved_credential: Mutex<Option<SavedCredential>>,
    clipboard_result: Mutex<bool>,
    last_copied: Mutex<Option<String>>,
    clipboard: Mutex<Option<String>>,
    recorded: Mutex<Vec<RecordedSystemCall>>,
}

impl Default for MockSystemActions {
    fn default() -> Self {
        Self::new()
    }
}

impl MockSystemActions {
    pub fn new() -> Self {
        Self {
            open_file_result: Mutex::new(true),
            share_result: Mutex::new(true),
            open_url_result: Mutex::new(true),
            open_app_settings_result: Mutex::new(true),
            print_file_result: Mutex::new(true),
            auth_status: Mutex::new(DeviceOwnerAuthStatus::Passed),
            saved_credential: Mutex::new(None),
            clipboard_result: Mutex::new(true),
            last_copied: Mutex::new(None),
            clipboard: Mutex::new(None),
            recorded: Mutex::new(Vec::new()),
        }
    }

    pub fn set_open_file_result(&self, handled: bool) {
        *lock(&self.open_file_result) = handled;
    }

    pub fn set_share_result(&self, presented: bool) {
        *lock(&self.share_result) = presented;
    }

    pub fn set_open_url_result(&self, opened: bool) {
        *lock(&self.open_url_result) = opened;
    }

    pub fn set_open_app_settings_result(&self, opened: bool) {
        *lock(&self.open_app_settings_result) = opened;
    }

    pub fn set_print_file_result(&self, printed: bool) {
        *lock(&self.print_file_result) = printed;
    }

    pub fn set_auth_result(&self, authenticated: bool) {
        *lock(&self.auth_status) = if authenticated {
            DeviceOwnerAuthStatus::Passed
        } else {
            DeviceOwnerAuthStatus::Cancelled
        };
    }

    pub fn set_auth_status(&self, status: DeviceOwnerAuthStatus) {
        *lock(&self.auth_status) = status;
    }

    pub fn set_saved_credential(&self, credential: Option<SavedCredential>) {
        *lock(&self.saved_credential) = credential;
    }

    pub fn set_clipboard_result(&self, copied: bool) {
        *lock(&self.clipboard_result) = copied;
    }

    /// Puts text on the fake clipboard, as if another app had copied it. `None` empties it.
    pub fn set_clipboard(&self, text: Option<&str>) {
        *lock(&self.clipboard) = text.map(str::to_owned);
    }

    /// What the fake clipboard holds now.
    pub fn clipboard(&self) -> Option<String> {
        lock(&self.clipboard).clone()
    }

    pub fn last_copied_text(&self) -> Option<String> {
        lock(&self.last_copied).clone()
    }

    pub fn recorded_calls(&self) -> Vec<RecordedSystemCall> {
        lock(&self.recorded).clone()
    }
}

impl SystemActions for MockSystemActions {
    fn open_file(
        &self,
        file: &ResolvedFile,
        cancel: &CancelFlag,
    ) -> Result<bool, SystemActionError> {
        if cancel.is_cancelled() {
            return Err(SystemActionError::Cancelled);
        }
        lock(&self.recorded).push(RecordedSystemCall::OpenFile {
            id: file.info.id.clone(),
            name: file.info.name.clone(),
            mime_type: file.info.mime_type.clone(),
        });
        Ok(*lock(&self.open_file_result))
    }

    fn share(
        &self,
        request: &ShareRequest,
        cancel: &CancelFlag,
    ) -> Result<bool, SystemActionError> {
        if cancel.is_cancelled() {
            return Err(SystemActionError::Cancelled);
        }
        lock(&self.recorded).push(RecordedSystemCall::Share {
            file_ids: request.files.iter().map(|f| f.info.id.clone()).collect(),
            text: request.text.clone(),
            title: request.title.clone(),
        });
        Ok(*lock(&self.share_result))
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
        lock(&self.recorded).push(RecordedSystemCall::OpenUrl {
            url: url.to_owned(),
            in_app,
        });
        Ok(*lock(&self.open_url_result))
    }

    fn haptic(&self, kind: HapticKind) -> bool {
        lock(&self.recorded).push(RecordedSystemCall::Haptic { kind });
        true
    }

    fn confirm_device_owner(
        &self,
        reason: &str,
        cancel: &CancelFlag,
    ) -> Result<bool, SystemActionError> {
        Ok(self.confirm_device_owner_status(reason, cancel)? == DeviceOwnerAuthStatus::Passed)
    }

    fn confirm_device_owner_status(
        &self,
        reason: &str,
        cancel: &CancelFlag,
    ) -> Result<DeviceOwnerAuthStatus, SystemActionError> {
        if cancel.is_cancelled() {
            return Err(SystemActionError::Cancelled);
        }
        lock(&self.recorded).push(RecordedSystemCall::ConfirmDeviceOwner {
            reason: reason.to_owned(),
        });
        Ok(*lock(&self.auth_status))
    }

    fn save_credentials(
        &self,
        username: &str,
        _password: &str,
        cancel: &CancelFlag,
    ) -> Result<bool, SystemActionError> {
        if cancel.is_cancelled() {
            return Err(SystemActionError::Cancelled);
        }
        lock(&self.recorded).push(RecordedSystemCall::SaveCredentials {
            username: username.to_owned(),
        });
        Ok(*lock(&self.auth_status) == DeviceOwnerAuthStatus::Passed)
    }

    fn pick_credentials(
        &self,
        domain: Option<&str>,
        cancel: &CancelFlag,
    ) -> Result<Option<SavedCredential>, SystemActionError> {
        if cancel.is_cancelled() {
            return Err(SystemActionError::Cancelled);
        }
        lock(&self.recorded).push(RecordedSystemCall::PickCredentials {
            domain: domain.map(str::to_owned),
        });
        Ok(lock(&self.saved_credential).clone())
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
        *lock(&self.last_copied) = Some(text.to_owned());
        lock(&self.recorded).push(RecordedSystemCall::CopyText {
            label: label.map(str::to_owned),
            byte_len: text.len(),
            sensitive,
        });
        let copied = *lock(&self.clipboard_result);
        if copied {
            self.set_clipboard(Some(text));
        }
        Ok(copied)
    }

    fn read_text(&self, cancel: &CancelFlag) -> Result<Option<String>, SystemActionError> {
        if cancel.is_cancelled() {
            return Err(SystemActionError::Cancelled);
        }
        lock(&self.recorded).push(RecordedSystemCall::ReadText);
        Ok(self.clipboard())
    }

    fn print_file(
        &self,
        file: &ResolvedFile,
        cancel: &CancelFlag,
    ) -> Result<bool, SystemActionError> {
        if cancel.is_cancelled() {
            return Err(SystemActionError::Cancelled);
        }
        lock(&self.recorded).push(RecordedSystemCall::PrintFile {
            id: file.info.id.clone(),
            name: file.info.name.clone(),
            mime_type: file.info.mime_type.clone(),
        });
        Ok(*lock(&self.print_file_result))
    }

    fn open_app_settings(
        &self,
        page: AppSettingsPage,
        cancel: &CancelFlag,
    ) -> Result<bool, SystemActionError> {
        if cancel.is_cancelled() {
            return Err(SystemActionError::Cancelled);
        }
        lock(&self.recorded).push(RecordedSystemCall::OpenAppSettings { page });
        Ok(*lock(&self.open_app_settings_result))
    }
}
