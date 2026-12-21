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

    /// Offers to save credentials into the platform password manager. Default returns `Ok(false)`.
    fn save_credentials(
        &self,
        _username: &str,
        _password: &str,
        _cancel: &CancelFlag,
    ) -> Result<bool, SystemActionError> {
        Ok(false)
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
        }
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
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Deterministic in-memory [`SystemActions`] stub for headless `perigee test` and unit tests.
pub struct MockSystemActions {
    open_file_result: Mutex<bool>,
    share_result: Mutex<bool>,
    open_url_result: Mutex<bool>,
    auth_result: Mutex<bool>,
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
            auth_result: Mutex::new(true),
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

    pub fn set_auth_result(&self, authenticated: bool) {
        *lock(&self.auth_result) = authenticated;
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
        if cancel.is_cancelled() {
            return Err(SystemActionError::Cancelled);
        }
        lock(&self.recorded).push(RecordedSystemCall::ConfirmDeviceOwner {
            reason: reason.to_owned(),
        });
        Ok(*lock(&self.auth_result))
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
        Ok(*lock(&self.auth_result))
    }
}
