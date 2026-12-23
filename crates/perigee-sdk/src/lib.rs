//! Public contracts for plugins. Extensions depend on this crate and `perigee-types` only.
//!
//! The built-in components and the bundled assets use nothing else, so anything they can do, an
//! outside plugin can do too.

#![forbid(unsafe_code)]

mod bundle;
pub mod call;
pub mod files;
pub mod grants;
pub mod limits;
pub mod module;
pub mod observer;
mod registry;
pub mod secrets;
pub mod sockets;

pub use bundle::{BundleProvider, BundleRequest, ProviderError};
pub use call::{CallScope, WithCall, current_call, enter_call, with_call};
pub use files::{
    FileExporter, FileInfo, FileStore, FileStoreError, FileStoreLimits, FileWriteSink,
    LocalFileStore, MemoryFileStore, ResolvedFile, infer_mime_type, sanitize_file_name,
    validate_file_id, validate_folder,
};
pub use grants::{GrantPolicy, GrantSet, InvalidGrant};
pub use module::{
    Call, CancelFlag, ContextKind, ContextScope, DeferredSubmit, DeliveryClosed, ExitGuard,
    HandleRegistrar, Module, ModuleFactory, NoopHandleRegistrar, NoopStreamControl, PendingWork,
    Reply, Responder, StreamConnect, StreamControl, StreamSendError, StreamSender, StreamSink,
    StreamUpdate, Subscription, WorkerJob,
};
pub use observer::{
    Frame, Interests, LifecycleEvent, Observer, Origin, Samples, Span, SpanKind, Stack,
};
pub use registry::{
    DesignSelection, Plugin, PluginError, Registrar, Registry, RegistryBuilder, RegistryError,
    Renderer, Scripts,
};
pub use secrets::{MemorySecrets, SecretError, SecretStore};
pub use sockets::{
    AfterClose, SocketError, SocketErrorKind, SocketEvent, SocketEvents, SocketMessage,
    SocketReconnect, SocketRequest, WebSocket, WebSockets,
};

use perigee_types::Version;

/// What plugins can rely on. A plugin states the range it was written for.
pub const SDK_VERSION: Version = Version::new(0, 1);
