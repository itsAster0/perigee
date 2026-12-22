//! Extensible first-party OS system actions plugin (`@perigee/system`).
//!
//! Provides grant-gated `open_file`, `share`, and `open_url` backed by a pluggable
//! [`SystemActions`] host implementation and an optional shared [`FileStore`] so opaque file IDs
//! are resolved on the host without ever exposing raw filesystem paths to Luau.

#![forbid(unsafe_code)]

#[rustfmt::skip]
#[path = "../generated/rust/modules.rs"]
pub mod modules;

mod actions;

use std::sync::Arc;

use perigee_sdk::{
    Call, ContextScope, FileStore, FileStoreError, Module, ModuleFactory, Plugin, PluginError,
    Registrar, SDK_VERSION,
};
use perigee_types::{ModuleFault, ModuleSpec, VersionRange};

use crate::modules::{Pending, SystemAdapter, SystemModule, system};

pub use crate::actions::{
    AppSettingsPage, CallbackSystemActions, DeviceOwnerAuthStatus, HapticKind, MockSystemActions,
    RecordedSystemCall, SavedCredential, ShareRequest, SystemActionError, SystemActions,
    UnavailableSystemActions,
};

const MAX_SHARE_FILES: usize = 32;
const MAX_URL_BYTES: usize = 8192;
const MAX_CLIPBOARD_BYTES: usize = 64 * 1024;

/// Builder for [`SystemPlugin`].
pub struct SystemPluginBuilder {
    actions: Arc<dyn SystemActions>,
    file_store: Option<Arc<dyn FileStore>>,
    allowed_url_schemes: Vec<String>,
}

impl SystemPluginBuilder {
    pub fn new(actions: Arc<dyn SystemActions>) -> Self {
        Self {
            actions,
            file_store: None,
            allowed_url_schemes: vec!["http".to_owned(), "https".to_owned()],
        }
    }

    /// Attaches the shared app-owned [`FileStore`] used to resolve opaque file IDs for
    /// `system.open_file`, `system.share`, and `system.print_file`.
    pub fn file_store(mut self, store: Arc<dyn FileStore>) -> Self {
        self.file_store = Some(store);
        self
    }

    /// Adds an extra permitted URL scheme (e.g. `"mailto"` or `"tel"`) for `system.open_url`.
    pub fn allow_url_scheme(mut self, scheme: impl Into<String>) -> Self {
        let lower = scheme.into().trim().to_ascii_lowercase();
        if !lower.is_empty() && !self.allowed_url_schemes.contains(&lower) {
            self.allowed_url_schemes.push(lower);
        }
        self
    }

    pub fn build(self) -> SystemPlugin {
        SystemPlugin {
            shared: Arc::new(SystemShared {
                actions: self.actions,
                file_store: self.file_store,
                allowed_url_schemes: self.allowed_url_schemes,
            }),
        }
    }
}

struct SystemShared {
    actions: Arc<dyn SystemActions>,
    file_store: Option<Arc<dyn FileStore>>,
    allowed_url_schemes: Vec<String>,
}

/// First-party pluggable system actions plugin registering `@perigee/system`.
#[derive(Clone)]
pub struct SystemPlugin {
    shared: Arc<SystemShared>,
}

impl Default for SystemPlugin {
    fn default() -> Self {
        Self::builder(Arc::new(UnavailableSystemActions)).build()
    }
}

impl SystemPlugin {
    pub fn builder(actions: Arc<dyn SystemActions>) -> SystemPluginBuilder {
        SystemPluginBuilder::new(actions)
    }
}

impl Plugin for SystemPlugin {
    fn id(&self) -> &'static str {
        "@perigee/system"
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar) -> Result<(), PluginError> {
        registrar.module(Arc::new(SystemFactory {
            spec: system::spec(),
            shared: Arc::clone(&self.shared),
        }));
        registrar.script(system::SCRIPT);
        Ok(())
    }
}

struct SystemFactory {
    spec: ModuleSpec,
    shared: Arc<SystemShared>,
}

impl ModuleFactory for SystemFactory {
    fn spec(&self) -> &ModuleSpec {
        &self.spec
    }

    fn open(&self, scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(SystemAdapter(SystemInstance {
            shared: Arc::clone(&self.shared),
            headless: scope.is_headless(),
        })))
    }
}

struct SystemInstance {
    shared: Arc<SystemShared>,
    headless: bool,
}

fn map_action_error(err: SystemActionError) -> ModuleFault {
    match err {
        SystemActionError::Unavailable(_) => ModuleFault::unavailable("system action unavailable"),
        SystemActionError::Cancelled => ModuleFault::cancelled("system action cancelled"),
        SystemActionError::Failed(_) => ModuleFault::unavailable("system action failed"),
    }
}

fn map_file_error(err: FileStoreError) -> ModuleFault {
    match err {
        FileStoreError::InvalidArgument(_) | FileStoreError::NotFound(_) => {
            ModuleFault::invalid_argument("file id not found")
        }
        FileStoreError::LimitExceeded(_) => ModuleFault::limit("file limit exceeded"),
        FileStoreError::Unavailable(_) | FileStoreError::Io(_) => {
            ModuleFault::unavailable("file store unavailable")
        }
    }
}

fn validate_url(url: &str, allowed_schemes: &[String]) -> Result<String, ModuleFault> {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_URL_BYTES {
        return Err(ModuleFault::invalid_argument("invalid URL length"));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(ModuleFault::invalid_argument(
            "URL contains control characters",
        ));
    }
    let Some((scheme, rest)) = trimmed.split_once(':') else {
        return Err(ModuleFault::invalid_argument("URL must include a scheme"));
    };
    let scheme_lower = scheme.to_ascii_lowercase();
    if !allowed_schemes.contains(&scheme_lower) {
        return Err(ModuleFault::denied("URL scheme is not allowed"));
    }
    if (scheme_lower == "http" || scheme_lower == "https") && !rest.starts_with("//") {
        return Err(ModuleFault::invalid_argument(
            "http/https URL must include authority",
        ));
    }
    Ok(trimmed.to_owned())
}

impl SystemModule for SystemInstance {
    fn open_file(
        &mut self,
        _cx: &mut Call<'_>,
        args: system::OpenFileArgs,
    ) -> Result<Pending<system::OpenFileResult>, ModuleFault> {
        let Some(store) = self.shared.file_store.clone() else {
            return Err(ModuleFault::unavailable(
                "system.open_file requires a configured FileStore",
            ));
        };
        let resolved = store
            .resolve(&args.id)
            .map_err(map_file_error)?
            .ok_or_else(|| ModuleFault::invalid_argument("file id not found"))?;
        let actions = Arc::clone(&self.shared.actions);
        Ok(Pending::worker(move |cancel| {
            if cancel.is_cancelled() {
                return Err(ModuleFault::cancelled("open_file cancelled"));
            }
            actions
                .open_file(&resolved, &cancel)
                .map_err(map_action_error)
        }))
    }

    fn share(
        &mut self,
        cx: &mut Call<'_>,
        args: system::ShareArgs,
    ) -> Result<Pending<system::ShareResult>, ModuleFault> {
        let file_ids = args.files.unwrap_or_default();
        let text = args.text.filter(|s| !s.is_empty());
        let title = args.title.filter(|s| !s.trim().is_empty());
        if file_ids.is_empty() && text.is_none() {
            return Err(ModuleFault::invalid_argument(
                "share requires at least one file id or non-empty text",
            ));
        }
        if file_ids.len() > MAX_SHARE_FILES {
            return Err(ModuleFault::limit("share exceeds maximum file count"));
        }

        let mut resolved_files = Vec::with_capacity(file_ids.len());
        if !file_ids.is_empty() {
            if !cx.scope.has_grant("files.read") {
                return Err(ModuleFault::denied(
                    "sharing files requires the files.read grant",
                ));
            }
            let Some(store) = self.shared.file_store.clone() else {
                return Err(ModuleFault::unavailable(
                    "sharing files requires a configured FileStore",
                ));
            };
            for id in &file_ids {
                let resolved = store
                    .resolve(id)
                    .map_err(map_file_error)?
                    .ok_or_else(|| ModuleFault::invalid_argument("file id not found"))?;
                resolved_files.push(resolved);
            }
        }

        let request = ShareRequest {
            files: resolved_files,
            text,
            title,
        };
        let actions = Arc::clone(&self.shared.actions);
        Ok(Pending::worker(move |cancel| {
            if cancel.is_cancelled() {
                return Err(ModuleFault::cancelled("share cancelled"));
            }
            actions.share(&request, &cancel).map_err(map_action_error)
        }))
    }

    fn open_url(
        &mut self,
        _cx: &mut Call<'_>,
        args: system::OpenUrlArgs,
    ) -> Result<Pending<system::OpenUrlResult>, ModuleFault> {
        let url = validate_url(&args.url, &self.shared.allowed_url_schemes)?;
        let in_app = args.in_app.unwrap_or(false);
        let actions = Arc::clone(&self.shared.actions);
        Ok(Pending::worker(move |cancel| {
            if cancel.is_cancelled() {
                return Err(ModuleFault::cancelled("open_url cancelled"));
            }
            actions
                .open_url(&url, in_app, &cancel)
                .map_err(map_action_error)
        }))
    }

    fn haptic(
        &mut self,
        _cx: &mut Call<'_>,
        args: system::HapticArgs,
    ) -> Result<system::HapticResult, ModuleFault> {
        let kind = match args.kind {
            system::HapticArgsKind::Tick => HapticKind::Tick,
            system::HapticArgsKind::ToggleOn => HapticKind::ToggleOn,
            system::HapticArgsKind::ToggleOff => HapticKind::ToggleOff,
            system::HapticArgsKind::Confirm => HapticKind::Confirm,
            system::HapticArgsKind::Reject => HapticKind::Reject,
            system::HapticArgsKind::Threshold => HapticKind::Threshold,
            system::HapticArgsKind::LongPress => HapticKind::LongPress,
            system::HapticArgsKind::Open => HapticKind::Open,
        };
        Ok(self.shared.actions.haptic(kind))
    }

    fn confirm_device_owner(
        &mut self,
        _cx: &mut Call<'_>,
        args: system::ConfirmDeviceOwnerArgs,
    ) -> Result<Pending<system::ConfirmDeviceOwnerResult>, ModuleFault> {
        let reason = args.reason.trim().to_owned();
        if reason.is_empty() || reason.len() > 256 {
            return Err(ModuleFault::invalid_argument(
                "confirm_device_owner reason must be 1..=256 bytes",
            ));
        }
        let pass_without_lock = args.pass_without_lock.unwrap_or(false);
        let actions = Arc::clone(&self.shared.actions);
        Ok(Pending::worker(move |cancel| {
            if cancel.is_cancelled() {
                return Err(ModuleFault::cancelled("confirm_device_owner cancelled"));
            }
            let status = actions
                .confirm_device_owner_status(&reason, &cancel)
                .map_err(map_action_error)?;
            Ok(match status {
                DeviceOwnerAuthStatus::Passed => true,
                DeviceOwnerAuthStatus::NoLock => pass_without_lock,
                DeviceOwnerAuthStatus::Cancelled | DeviceOwnerAuthStatus::Unavailable => false,
            })
        }))
    }

    fn confirm_device_owner_status(
        &mut self,
        _cx: &mut Call<'_>,
        args: system::ConfirmDeviceOwnerStatusArgs,
    ) -> Result<Pending<system::ConfirmDeviceOwnerStatusResult>, ModuleFault> {
        let reason = args.reason.trim().to_owned();
        if reason.is_empty() || reason.len() > 256 {
            return Err(ModuleFault::invalid_argument(
                "confirm_device_owner_status reason must be 1..=256 bytes",
            ));
        }
        let actions = Arc::clone(&self.shared.actions);
        Ok(Pending::worker(move |cancel| {
            if cancel.is_cancelled() {
                return Err(ModuleFault::cancelled(
                    "confirm_device_owner_status cancelled",
                ));
            }
            let status = actions
                .confirm_device_owner_status(&reason, &cancel)
                .map_err(map_action_error)?;
            Ok(match status {
                DeviceOwnerAuthStatus::Passed => system::ConfirmDeviceOwnerStatusResult::Passed,
                DeviceOwnerAuthStatus::Cancelled => {
                    system::ConfirmDeviceOwnerStatusResult::Cancelled
                }
                DeviceOwnerAuthStatus::NoLock => system::ConfirmDeviceOwnerStatusResult::NoLock,
                DeviceOwnerAuthStatus::Unavailable => {
                    system::ConfirmDeviceOwnerStatusResult::Unavailable
                }
            })
        }))
    }

    fn save_credentials(
        &mut self,
        _cx: &mut Call<'_>,
        args: system::SaveCredentialsArgs,
    ) -> Result<Pending<system::SaveCredentialsResult>, ModuleFault> {
        let username = args.username.trim().to_owned();
        if username.is_empty()
            || username.len() > 256
            || args.password.is_empty()
            || args.password.len() > 1024
        {
            return Err(ModuleFault::invalid_argument(
                "save_credentials requires non-empty bounded username and password",
            ));
        }
        let password = args.password;
        let actions = Arc::clone(&self.shared.actions);
        Ok(Pending::worker(move |cancel| {
            if cancel.is_cancelled() {
                return Err(ModuleFault::cancelled("save_credentials cancelled"));
            }
            actions
                .save_credentials(&username, &password, &cancel)
                .map_err(map_action_error)
        }))
    }

    fn pick_credentials(
        &mut self,
        _cx: &mut Call<'_>,
        args: system::PickCredentialsArgs,
    ) -> Result<Pending<system::PickCredentialsResult>, ModuleFault> {
        let domain = args
            .domain
            .map(|d| d.trim().to_owned())
            .filter(|d| !d.is_empty());
        if domain.as_ref().is_some_and(|d| d.len() > 256) {
            return Err(ModuleFault::invalid_argument(
                "pick_credentials domain exceeds 256 bytes",
            ));
        }
        let actions = Arc::clone(&self.shared.actions);
        Ok(Pending::worker(move |cancel| {
            if cancel.is_cancelled() {
                return Err(ModuleFault::cancelled("pick_credentials cancelled"));
            }
            let picked = actions
                .pick_credentials(domain.as_deref(), &cancel)
                .map_err(map_action_error)?;
            Ok(picked.map(|cred| system::PickCredentialsResultItem {
                password: cred.password,
                username: cred.username,
            }))
        }))
    }

    fn copy_text(
        &mut self,
        _cx: &mut Call<'_>,
        args: system::CopyTextArgs,
    ) -> Result<Pending<system::CopyTextResult>, ModuleFault> {
        if args.text.is_empty() || args.text.len() > MAX_CLIPBOARD_BYTES {
            return Err(ModuleFault::invalid_argument(
                "copy_text requires non-empty text <= 64 KiB",
            ));
        }
        let label = args
            .label
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        if label.as_ref().is_some_and(|s| s.len() > 128) {
            return Err(ModuleFault::invalid_argument(
                "copy_text label exceeds 128 bytes",
            ));
        }
        let text = args.text;
        let sensitive = args.sensitive.unwrap_or(false);
        let actions = Arc::clone(&self.shared.actions);
        Ok(Pending::worker(move |cancel| {
            if cancel.is_cancelled() {
                return Err(ModuleFault::cancelled("copy_text cancelled"));
            }
            actions
                .copy_text(&text, label.as_deref(), sensitive, &cancel)
                .map_err(map_action_error)
        }))
    }

    fn read_text(
        &mut self,
        _cx: &mut Call<'_>,
        _args: system::ReadTextArgs,
    ) -> Result<Pending<system::ReadTextResult>, ModuleFault> {
        let actions = Arc::clone(&self.shared.actions);
        Ok(Pending::worker(move |cancel| {
            if cancel.is_cancelled() {
                return Err(ModuleFault::cancelled("read_text cancelled"));
            }
            match actions.read_text(&cancel) {
                Ok(Some(text)) if text.len() > MAX_CLIPBOARD_BYTES => {
                    Err(ModuleFault::limit("clipboard text exceeds 64 KiB"))
                }
                Ok(text) => Ok(text.filter(|text| !text.is_empty())),
                Err(SystemActionError::Cancelled) => {
                    Err(ModuleFault::cancelled("read_text cancelled"))
                }
                Err(SystemActionError::Unavailable(_) | SystemActionError::Failed(_)) => Ok(None),
            }
        }))
    }

    fn print_file(
        &mut self,
        _cx: &mut Call<'_>,
        args: system::PrintFileArgs,
    ) -> Result<Pending<system::PrintFileResult>, ModuleFault> {
        let Some(store) = self.shared.file_store.clone() else {
            return Err(ModuleFault::unavailable(
                "system.print_file requires a configured FileStore",
            ));
        };
        let resolved = store
            .resolve(&args.id)
            .map_err(map_file_error)?
            .ok_or_else(|| ModuleFault::invalid_argument("file id not found"))?;
        let actions = Arc::clone(&self.shared.actions);
        Ok(Pending::worker(move |cancel| {
            if cancel.is_cancelled() {
                return Err(ModuleFault::cancelled("print_file cancelled"));
            }
            match actions.print_file(&resolved, &cancel) {
                Ok(printed) => Ok(printed),
                Err(SystemActionError::Unavailable(_)) => Ok(false),
                Err(err) => Err(map_action_error(err)),
            }
        }))
    }

    fn open_app_settings(
        &mut self,
        _cx: &mut Call<'_>,
        args: system::OpenAppSettingsArgs,
    ) -> Result<Pending<system::OpenAppSettingsResult>, ModuleFault> {
        if self.headless {
            return Err(ModuleFault::unavailable("open_app_settings requires UI"));
        }
        let page = match args.page {
            None | Some(system::OpenAppSettingsArgsPage::Details) => AppSettingsPage::Details,
            Some(system::OpenAppSettingsArgsPage::Notifications) => AppSettingsPage::Notifications,
            Some(system::OpenAppSettingsArgsPage::PromotedNotifications) => {
                AppSettingsPage::PromotedNotifications
            }
        };
        let actions = Arc::clone(&self.shared.actions);
        Ok(Pending::worker(move |cancel| {
            if cancel.is_cancelled() {
                return Err(ModuleFault::cancelled("open_app_settings cancelled"));
            }
            actions
                .open_app_settings(page, &cancel)
                .map_err(map_action_error)
        }))
    }
}
