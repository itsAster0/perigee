//! Engine types as records that the generator understands. Batches don't pass through here: their
//! bytes belong to Perigee and stay the same under any other transport.

use std::collections::BTreeMap;
use std::fmt::{self, Write as _};

use boltffi::{data, error};
use perigee_core::{
    InspectError, Inspection, LoadError, MountEvent, MountId, Refused, ReloadError, ReloadState,
    Renderer, Usage,
};
use perigee_types::error::Diagnostic;
use perigee_types::schema::ProviderSpec;
use perigee_types::wire::{Target, WireError};
use perigee_types::{AttachmentId, Fault, MountGen, SurfaceId};

#[data]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PerigeeErrorCode {
    Stopped,
    NoMount,
    Retired,
    Full,
    Invalid,
    /// The other side speaks another version. Nothing can work until one of them is rebuilt.
    Protocol,
    Malformed,
    Incompatible,
    /// No bundle could be loaded.
    Unavailable,
    Panicked,
}

/// One class with a code, because a shrinker may merge classes and then names the wrong one.
#[error]
#[derive(Clone, Debug, PartialEq)]
pub struct PerigeeError {
    pub code: PerigeeErrorCode,
    /// For logs.
    pub reason: String,
}

impl PerigeeError {
    pub fn new(code: PerigeeErrorCode, reason: &dyn fmt::Display) -> Self {
        let reason = reason.to_string();
        Self { code, reason }
    }
}

impl From<Refused> for PerigeeError {
    fn from(refused: Refused) -> Self {
        let code = match &refused {
            Refused::Stopped => PerigeeErrorCode::Stopped,
            Refused::NoMount => PerigeeErrorCode::NoMount,
            Refused::Retired => PerigeeErrorCode::Retired,
            Refused::Full => PerigeeErrorCode::Full,
            Refused::Invalid(_) => PerigeeErrorCode::Invalid,
            Refused::Wire(WireError::Protocol { .. }) => PerigeeErrorCode::Protocol,
            Refused::Wire(_) => PerigeeErrorCode::Malformed,
            Refused::Incompatible(_) => PerigeeErrorCode::Incompatible,
        };
        Self::new(code, &refused)
    }
}

impl From<LoadError> for PerigeeError {
    fn from(error: LoadError) -> Self {
        let code = match &error {
            LoadError::Provider(_) => PerigeeErrorCode::Unavailable,
            LoadError::Pack(_) => PerigeeErrorCode::Incompatible,
        };
        Self::new(code, &error)
    }
}

impl From<ReloadError> for PerigeeError {
    fn from(error: ReloadError) -> Self {
        let code = match &error {
            ReloadError::Unavailable(_) => PerigeeErrorCode::Unavailable,
            ReloadError::Stopped => PerigeeErrorCode::Stopped,
            ReloadError::Pack(_) => PerigeeErrorCode::Incompatible,
            ReloadError::OverBudget => PerigeeErrorCode::Full,
        };
        Self::new(code, &error)
    }
}

impl From<InspectError> for PerigeeError {
    fn from(error: InspectError) -> Self {
        let code = match &error {
            InspectError::Unavailable => PerigeeErrorCode::Unavailable,
            InspectError::Stopped => PerigeeErrorCode::Stopped,
            InspectError::NoSurface => PerigeeErrorCode::NoMount,
        };
        Self::new(code, &error)
    }
}

fn push_json_str(out: &mut String, text: &str) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Encodes a safe debug-only `Inspection` snapshot as JSON with zero private prop values.
/// The 64-bit selection id is a string because JSON readers often lose large integers.
pub(crate) fn inspection_json(inspection: &Inspection) -> String {
    let mut out = String::with_capacity(512);
    let reload_state = match inspection.reload_state {
        ReloadState::Fresh => "fresh",
        ReloadState::Stale => "stale",
    };
    let _ = write!(
        out,
        "{{\"surface\":{},\"mount_gen\":{},\"rev\":{},\"env_rev\":{},\"reload_state\":\"{}\",\"selection_id\":\"{}\",\"design\":",
        inspection.surface.0,
        inspection.mount_gen.0,
        inspection.rev.0,
        inspection.env_rev.0,
        reload_state,
        inspection.selection_id,
    );
    match &inspection.design {
        Some(design) => push_json_str(&mut out, design),
        None => out.push_str("null"),
    }
    out.push_str(",\"providers\":{");
    for (idx, (component, provider)) in inspection.providers.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        push_json_str(&mut out, component);
        out.push(':');
        push_json_str(&mut out, provider);
    }
    out.push_str("},\"tree\":[");
    for (idx, node) in inspection.nodes.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        let _ = write!(
            out,
            "{{\"id\":{},\"kind\":{},\"component\":",
            node.id.0, node.kind.0
        );
        push_json_str(&mut out, &node.component);
        out.push_str(",\"parent\":");
        match node.parent {
            Some(parent) => {
                let _ = write!(out, "{}", parent.0);
            }
            None => out.push_str("null"),
        }
        let _ = write!(
            out,
            ",\"binding_gen\":{},\"events\":{},\"measure_rev\":",
            node.binding_gen.0, node.events.0
        );
        match node.measure_rev {
            Some(rev) => {
                let _ = write!(out, "{}", rev.0);
            }
            None => out.push_str("null"),
        }
        out.push_str(",\"props\":[");
        for (pidx, prop) in node.props.iter().enumerate() {
            if pidx > 0 {
                out.push(',');
            }
            let _ = write!(out, "{{\"id\":{},\"name\":", prop.id.0);
            push_json_str(&mut out, &prop.name);
            out.push_str(",\"kind\":");
            push_json_str(&mut out, prop.kind);
            out.push('}');
        }
        let _ = write!(
            out,
            "],\"rect\":{{\"x\":{},\"y\":{},\"w\":{},\"h\":{}}},\"content\":",
            node.rect.x, node.rect.y, node.rect.w, node.rect.h
        );
        match node.content {
            Some((w, h)) => {
                let _ = write!(out, "{{\"w\":{w},\"h\":{h}}}");
            }
            None => out.push_str("null"),
        }
        out.push('}');
    }
    out.push_str("],\"props\":{");
    for (idx, node) in inspection.nodes.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        let _ = write!(out, "\"{}\":[", node.id.0);
        for (pidx, prop) in node.props.iter().enumerate() {
            if pidx > 0 {
                out.push(',');
            }
            let _ = write!(out, "{{\"id\":{},\"name\":", prop.id.0);
            push_json_str(&mut out, &prop.name);
            out.push_str(",\"kind\":");
            push_json_str(&mut out, prop.kind);
            out.push('}');
        }
        out.push(']');
    }
    out.push_str("},\"rects\":{");
    for (idx, node) in inspection.nodes.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        let _ = write!(
            out,
            "\"{}\":{{\"x\":{},\"y\":{},\"w\":{},\"h\":{}}}",
            node.id.0, node.rect.x, node.rect.y, node.rect.w, node.rect.h
        );
    }
    let w = &inspection.worker_stats;
    let s = &inspection.stream_stats;
    let h = &inspection.handles;
    let _ = write!(
        out,
        "}},\"tasks\":{{\"active_tasks\":{},\"active_streams\":{},\"workers\":{{\"active_jobs\":{},\"active_deferred\":{},\"active_threads\":{},\"panicked_workers\":{},\"retired_plugins\":{}}},\"streams\":{{\"active_streams\":{},\"buffered_bytes\":{},\"cancelled_streams\":{},\"overflowed_streams\":{}}}}},\"handles\":{{\"live\":{},\"peak\":{},\"refusals\":{},\"active_leases\":{}}}}}",
        inspection.active_tasks,
        inspection.active_streams,
        w.active_jobs,
        w.active_deferred,
        w.active_threads,
        w.panicked_workers,
        w.retired_plugins,
        s.active_streams,
        s.buffered_bytes.used,
        s.cancelled_streams,
        s.overflowed_streams,
        h.live,
        h.peak,
        h.refusals,
        h.active_leases,
    );
    out
}

#[data]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PerigeeMount {
    pub surface: u32,
    pub mount_gen: u32,
}

impl From<MountId> for PerigeeMount {
    fn from(mount: MountId) -> Self {
        Self {
            surface: mount.surface.0,
            mount_gen: mount.mount_gen.0,
        }
    }
}

impl From<PerigeeMount> for MountId {
    fn from(mount: PerigeeMount) -> Self {
        Self {
            surface: SurfaceId(mount.surface),
            mount_gen: MountGen(mount.mount_gen),
        }
    }
}

#[data]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PerigeeTarget {
    pub mount: PerigeeMount,
    pub attachment: u64,
}

impl From<Target> for PerigeeTarget {
    fn from(target: Target) -> Self {
        let Target {
            surface,
            mount_gen,
            attachment: AttachmentId(attachment),
        } = target;
        let mount = MountId { surface, mount_gen }.into();
        Self { mount, attachment }
    }
}

#[data]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PerigeeEventKind {
    Started,
    FirstFrameApplied,
    Healthy,
    /// No layout, and the last frame stays.
    BlockedKeepFrame,
    /// No layout, and the host shows its own screen.
    BlockedFallback,
    Resumed,
    RendererLost,
    Contained,
    Warning,
    ReportsDropped,
    Failed,
    Disposed,
}

/// A mount's report. Fields that a kind doesn't use are empty.
#[data]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PerigeeEvent {
    pub mount: PerigeeMount,
    pub kind: PerigeeEventKind,
    /// The stable names of the fault's code and phase.
    pub code: String,
    pub phase: String,
    pub incident: u64,
    /// For logs and developer tools. Never show it in an app.
    pub message: String,
    pub count: u32,
}

impl PerigeeEvent {
    pub(crate) fn new(mount: MountId, event: MountEvent) -> Self {
        use PerigeeEventKind as Kind;
        use perigee_core::Recovery;

        let plain = |kind| Self {
            mount: mount.into(),
            kind,
            code: String::new(),
            phase: String::new(),
            incident: 0,
            message: String::new(),
            count: 0,
        };
        let fault = |kind, fault: Fault, diagnostic: Diagnostic| Self {
            code: fault.code.name().to_owned(),
            phase: fault.phase.name().to_owned(),
            incident: fault.incident,
            message: diagnostic.message().to_owned(),
            ..plain(kind)
        };
        match event {
            MountEvent::Started => plain(Kind::Started),
            MountEvent::FirstFrameApplied => plain(Kind::FirstFrameApplied),
            MountEvent::Healthy => plain(Kind::Healthy),
            MountEvent::Blocked {
                fault: cause,
                diagnostic,
                recovery,
            } => {
                let kind = match recovery {
                    Recovery::KeepFrame => Kind::BlockedKeepFrame,
                    Recovery::NativeFallback => Kind::BlockedFallback,
                };
                fault(kind, cause, diagnostic)
            }
            MountEvent::Resumed => plain(Kind::Resumed),
            MountEvent::RendererLost => plain(Kind::RendererLost),
            MountEvent::Contained {
                fault: cause,
                diagnostic,
            } => fault(Kind::Contained, cause, diagnostic),
            MountEvent::Warning(message) => Self {
                message,
                ..plain(Kind::Warning)
            },
            MountEvent::ReportsDropped(count) => Self {
                count: count.try_into().unwrap_or(u32::MAX),
                ..plain(Kind::ReportsDropped)
            },
            MountEvent::Failed {
                fault: cause,
                diagnostic,
            } => fault(Kind::Failed, cause, diagnostic),
            MountEvent::Disposed => plain(Kind::Disposed),
        }
    }
}

#[data]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PerigeeEntry {
    pub key: String,
    pub value: String,
}

/// Host-supplied startup paths and key-value configuration passed into an app's bridge.
#[data]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PerigeeHostConfig {
    /// App-private persistent storage directory (e.g. Android `filesDir`, iOS `Application Support`).
    pub data_dir: Option<String>,
    /// App-private cache directory (e.g. Android `cacheDir`, iOS `Caches`).
    pub cache_dir: Option<String>,
    /// Optional app-defined startup entries.
    pub entries: Vec<PerigeeEntry>,
}

impl PerigeeHostConfig {
    /// Converts `entries` into a sorted key-value map.
    pub fn entries_map(&self) -> BTreeMap<String, String> {
        self.entries
            .iter()
            .map(|entry| (entry.key.clone(), entry.value.clone()))
            .collect()
    }

    /// Returns the last value registered under `key`, if any.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries
            .iter()
            .rev()
            .find(|entry| entry.key == key)
            .map(|entry| entry.value.as_str())
    }

    /// Returns the platform UTC offset in minutes supplied via `perigee.utc_offset_minutes`, if any.
    pub fn utc_offset_minutes(&self) -> Option<i32> {
        self.get(perigee_types::HOST_UTC_OFFSET_MINUTES_KEY)?
            .trim()
            .parse::<i32>()
            .ok()
    }

    /// Returns the platform IANA timezone identifier supplied via `perigee.timezone_id`, if any.
    pub fn timezone_id(&self) -> Option<&str> {
        self.get(perigee_types::HOST_TIMEZONE_ID_KEY)
    }

    /// Applies process-wide host defaults carried in this config (such as the platform UTC offset
    /// for `@perigee/util` on Android and iOS devices without `/etc/localtime`).
    pub fn apply_host_defaults(&self) {
        if let Some(offset) = self.utc_offset_minutes() {
            perigee_types::set_host_utc_offset_minutes(offset);
        }
    }
}

pub(crate) fn entries(entries: Vec<PerigeeEntry>) -> BTreeMap<String, String> {
    let pair = |entry: PerigeeEntry| (entry.key, entry.value);
    entries.into_iter().map(pair).collect()
}

/// A native control that can draw a component.
#[data]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PerigeeControl {
    pub id: String,
    pub design: String,
    pub component: String,
    pub fingerprint: u64,
    pub behaviors: Vec<String>,
    pub variants: Vec<String>,
}

/// A component and the control that this engine chose for it.
#[data]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PerigeeComponent {
    pub name: String,
    pub control: Option<String>,
}

/// What the native side can draw, and what the app chose from it.
#[data]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PerigeeRenderer {
    pub controls: Vec<PerigeeControl>,
    pub design: Option<String>,
    /// Component name to control ID.
    pub overrides: Vec<PerigeeEntry>,
}

impl From<PerigeeRenderer> for Renderer {
    fn from(renderer: PerigeeRenderer) -> Self {
        let names = |names: Vec<String>| names.into_iter().map(Into::into).collect();
        let control = |control: PerigeeControl| ProviderSpec {
            id: control.id.into(),
            design: control.design.into(),
            component: control.component.into(),
            fingerprint: control.fingerprint,
            behaviors: names(control.behaviors),
            variants: names(control.variants),
        };
        let choice = |entry: PerigeeEntry| (entry.key.into(), entry.value.into());
        Self {
            controls: renderer.controls.into_iter().map(control).collect(),
            design: renderer.design.map(Into::into),
            overrides: renderer.overrides.into_iter().map(choice).collect(),
        }
    }
}

/// Bytes and contexts in use, for diagnostics and leak checks.
#[data]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PerigeeUsage {
    pub heap_bytes: u64,
    pub ui_contexts: u64,
    pub headless_contexts: u64,
    pub queued_bytes: u64,
    pub queued_peak: u64,
    pub wire_bytes: u64,
    pub wire_peak: u64,
}

impl From<Usage> for PerigeeUsage {
    fn from(usage: Usage) -> Self {
        Self {
            heap_bytes: usage.heap_bytes.used as u64,
            ui_contexts: usage.ui_contexts.used as u64,
            headless_contexts: usage.headless_contexts.used as u64,
            queued_bytes: usage.queued_bytes.used as u64,
            queued_peak: usage.queued_bytes.peak as u64,
            wire_bytes: usage.wire_bytes.used as u64,
            wire_peak: usage.wire_bytes.peak as u64,
        }
    }
}
