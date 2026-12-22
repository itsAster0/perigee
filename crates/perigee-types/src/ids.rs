//! Numbers that name things. Each has its own type so that they can't be mixed up.

macro_rules! id {
    ($($(#[$doc:meta])* $name:ident($inner:ty);)*) => {$(
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(pub $inner);
    )*};
}

id! {
    /// A node in the retained tree. Never reused within a mount. Zero is the surface.
    NodeId(u64);
    /// A scope that owns nodes and nested scopes. Zero is the mount itself.
    OwnerId(u64);
    SurfaceId(u32);
    /// Increases each time a surface mounts again.
    MountGen(u32);
    /// One connection between a mount and a renderer. A mount can outlive several.
    AttachmentId(u64);
    /// Increases when a node gets a new handler or shows other data.
    BindingGen(u32);
    /// A committed version of the tree.
    Rev(u64);
    /// A version of the environment. It orders updates and never invalidates layout by itself.
    EnvRev(u64);
    /// Issued per island node by layout. Advances when content, constraints or relevant metrics change.
    MeasureRev(u64);
    /// Assigned per build from sorted component names. Never stored, never used by packs.
    ComponentId(u16);
    /// Explicit in the descriptor. `shared::FIRST` and above belong to Perigee.
    PropId(u16);
    /// Explicit in the descriptor, from 1 to `EventSet::MAX`.
    EventId(u8);
    /// Operation ID within a module descriptor. Explicit and 1-based.
    OpId(u16);
    /// One call from a script into a module. Unique within the process and never zero.
    CallId(u64);
    /// Pending async module call or timer. A call has the number of its `CallId`.
    TaskId(u64);
    /// Active owner-bound subscription within an execution context.
    StreamId(u64);
    /// Unique generation per execution context (UI or headless).
    ContextGen(u64);
    /// App session generation for session-scoped invalidation.
    SessionGen(u64);
    /// Advances when a context's grants change or are revoked.
    GrantEpoch(u64);
    /// Provider-authorized native attachment lease for a live controller handle.
    LeaseId(u64);
}

impl NodeId {
    /// The parent of the root. It is not a node itself.
    pub const SURFACE: Self = Self(0);
}

/// The events a node has handlers for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EventSet(pub u32);

impl EventSet {
    pub const MAX: u8 = 32;

    pub fn insert(&mut self, event: EventId) {
        self.0 |= Self::bit(event);
    }

    pub fn remove(&mut self, event: EventId) {
        self.0 &= !Self::bit(event);
    }

    pub fn contains(self, event: EventId) -> bool {
        self.0 & Self::bit(event) != 0
    }

    fn bit(event: EventId) -> u32 {
        // IDs out of range name no event, so they have no bit.
        match event.0 {
            1..=Self::MAX => 1 << (event.0 - 1),
            _ => 0,
        }
    }
}
