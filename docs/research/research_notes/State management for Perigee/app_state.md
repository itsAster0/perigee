# Application state for Perigee

## Which store model fits, and who owns each part?

### Takeaway

Use one convention for shared UI state. Create a Luau feature store at the nearest common owner, expose read functions and named actions, and implement both with ordinary scoped signals. Give complicated actions a pure transition function and route backend work through an app module. This builds on the [planned Luau API](../../../superpowers/specs/2026-12-18-perigee-design.md#the-lua-side) and [public plugin boundary](../../../ARCHITECTURE.md#the-extension-model).

### Cited Findings

- Perigee already chooses run-once components, reactive props, owner-bound tasks, signals, computed values and batching. An embedded mount can receive a bounded read-only input. Different trust domains use separate VMs. [Lua side](../../../superpowers/specs/2026-12-18-perigee-design.md#the-lua-side) and [execution and ownership](../../../ARCHITECTURE.md#execution-and-ownership).
- The app selects plugins. Modules declare schemas, grants, operation modes and limits. The engine checks delivery against owner, context, grant epoch and applicable mount generation. Plugin code uses SDK contracts, and only adapters handle binding-specific ownership. [Module contract](../../../ARCHITECTURE.md#1-modules-lua-libraries-backed-by-rust) and [transport rules](../../../ARCHITECTURE.md#engine-transport).
- The comparison below uses implementation evidence where scheduling and invalidation matter. The final column gives design judgments for Perigee.

| Candidate | Read and update model | Async work and debugging | Perigee fit and cost |
|---|---|---|---|
| Redux Toolkit or Rodux | Immutable reducer slices can use generated keyed entity helpers and selectors. [RTK adapter](https://redux.js.org/toolkit/api/createEntityAdapter) | Pure reducers support time travel with serializable inputs. Rodux wraps dispatch with middleware and normally flushes notifications on Roblox Heartbeat. [Replay](https://redux.js.org/usage/debugging), [actions](https://redux.js.org/faq/actions), [Rodux source](https://github.com/Roblox/rodux/blob/master/src/Store.lua) | Strong when many features react to a common event. A root store would need selector subscriptions, immutable update discipline and integration with Perigee’s flush. Borrow event conventions and entity indexing. |
| Elm-style update | Each message yields a model and a command. [Elm HTTP example](https://guide.elm-lang.org/effects/http) | Commands describe work and completions arrive as messages. [Elm effects](https://guide.elm-lang.org/effects/) | Easy to test a workflow by asserting the next state and requested effect. Routing every field edit through messages would add ceremony. Use this inside actions with branching async outcomes. |
| Zustand-style external store | The vanilla store iterates listeners on a changed state. Selector middleware evaluates the selector, then compares its output before notifying. [Store](https://github.com/pmndrs/zustand/blob/main/src/vanilla.ts), [selector](https://github.com/pmndrs/zustand/blob/main/src/middleware/subscribeWithSelector.ts) | A subscription observes changes. The selector interface itself does not identify the initiating action. [Selector implementation](https://github.com/pmndrs/zustand/blob/main/src/middleware/subscribeWithSelector.ts) | Useful facade for an existing external source. One broad store update can still run every subscribed selector. Direct keyed reads avoid introducing another listener registry. |
| XState-style machine | A machine can invoke an actor on entry and stop it on exit. [Invocation](https://stately.ai/docs/xstate/v5/invoke) | Inspection exposes events, snapshots and intermediate transitions. [Inspection](https://stately.ai/docs/xstate/v5/inspection) | Excellent for approval, cancellation and retry paths. A general actor interpreter duplicates scheduling responsibilities. Start with a tagged state and transition table in the feature that needs it. |
| Scoped signals | Solid’s context pattern creates shared state under a subtree owner. Perigee plans owned signals and tasks. [Solid context](https://docs.solidjs.com/reference/solid-js/components-context/create-context/), [Perigee Lua API](../../../superpowers/specs/2026-12-18-perigee-design.md#the-lua-side) | Dependencies reveal what changed. Named actions and recorded inputs are needed to explain why. [Perigee observability](../../../superpowers/specs/2026-12-18-perigee-design.md#observability) | Best default for this renderer. Private setters prevent unrelated components from writing shared state. Do not allocate an unbounded registry of signals for all historical records. |

### Inferences

- **Engine and SDK.** Keep the existing bounded scheduler, ownership, typed module calls, subscriptions, delivery checks and coherent renderer transactions. Never put a domain action type, query key, state tree or store subscription protocol into shared FFI. An app plugin can project server state into Lua while only resulting UI operations reach the renderer. [Extension rules](../../../ARCHITECTURE.md#extension-path) and [binary protocol](../../../superpowers/specs/2026-12-18-perigee-design.md#engine--native-protocol).
- **Standard library.** Ship the planned signal, computed, batch, owner and task primitives. Show a factory passed explicitly to children. A context lookup helper can follow repeated deep plumbing. Keep a reducer runner as a library example until real workflows demonstrate a common contract. No extra store scheduler or writable process singleton. [Lua API](../../../superpowers/specs/2026-12-18-perigee-design.md#the-lua-side) and [Solid context](https://docs.solidjs.com/reference/solid-js/components-context/create-context/).
- **Application.** A route owns a draft, the nearest shared feature owns selection or filter state, and an app repository owns server projections across VM boundaries. A Rust module instance may delegate to an app service scoped by authenticated identity and authorization. Expose only allowed projections to each context. Keep privileged rules and operations in the app backend. Use a bounded mount input for an already-owned read-only view. [Modules](../../../ARCHITECTURE.md#1-modules-lua-libraries-backed-by-rust) and [navigation](../../../superpowers/specs/2026-12-18-perigee-design.md#navigation).

### Gaps

- These are design comparisons. Perigee is still [planning the implementation](../../../../AGENTS.md). There is no measured selector, memory or latency advantage here. Compare a single-row edit, reorder, bulk replacement and repeated subscribe/dispose in the same headless fixture. Count selector calls, retained records, allocations, emitted operations and bytes. [Planned testing](../../../superpowers/specs/2026-12-18-perigee-design.md#testing).

## How should a real app manage keyed data, races, optimistic actions and replay?

### Takeaway

Keep one authoritative local cache in the app repository. Give Luau bounded projections and let named actions submit intents. Treat a query’s freshness, an entity’s version and a pending mutation’s identity as separate questions. [RTK Query cache behavior](https://redux.js.org/toolkit/rtk-query/usage/cache-behavior), [Apollo optimistic results](https://www.apollographql.com/docs/react/performance/optimistic-ui) and [Perigee modules](../../../ARCHITECTURE.md#1-modules-lua-libraries-backed-by-rust).

### Cited Findings

- RTK Query shares requests by endpoint and serialized arguments, counts subscribers and expires unused entries. It deliberately stores results independently across distinct queries. Normalized entities are a separate choice. [Cache behavior](https://redux.js.org/toolkit/rtk-query/usage/cache-behavior) and [entity adapter](https://redux.js.org/toolkit/api/createEntityAdapter).
- RTK’s async thunk example checks a current request ID on both fulfillment and rejection. TanStack Query can serialize mutations sharing a scope ID. [Request guard](https://redux.js.org/toolkit/api/createAsyncThunk) and [mutation scopes](https://tanstack.com/query/latest/docs/framework/react/guides/mutations#mutation-scopes).
- Apollo holds an optimistic version separately from confirmed data. RTK Query warns that inverse patches can race when writes overlap and recommends invalidating and refetching in that case. [Apollo](https://www.apollographql.com/docs/react/performance/optimistic-ui) and [RTK Query](https://redux.js.org/toolkit/rtk-query/usage/manual-cache-updates).
- Luau table cloning and freezing are shallow. A frozen outer table still permits mutation of unfrozen children. [Luau standard library](https://luau.org/library/#table-library).
- Perigee distinguishes coalescible latest values from ordered delivery with backpressure or explicit overflow. It proposes deterministic replay and traces without field values. [Module streams](../../../ARCHITECTURE.md#1-modules-lua-libraries-backed-by-rust) and [observability](../../../superpowers/specs/2026-12-18-perigee-design.md#observability).

### Inferences

1. **Model the data once.** For a task list and detail screen, index confirmed tasks by authenticated partition, type and stable ID. Store ordered IDs, freshness, status and pagination per query key, including canonical parameters. Normalize only records with compatible identity, field completeness and authorization. A summary must never erase unseen detail fields. Independent read-only pages can use a simple result cache with invalidation. Keep draft edits separate. [Cache trade-offs](https://redux.js.org/toolkit/rtk-query/usage/cache-behavior).
2. **Project a bounded window.** Use one module subscription for a list window. For complete snapshots, reconcile ordered IDs and update only changed keyed records in one batch. Preserve a stable accessor per observed key, release unused entries and handle deletion explicitly. A revision must cover all visible fields including pending status. Ordered patches require base versions and resnapshot on gaps or overflow. Coalescing isolated deltas loses changes. Avoid one native call per row. [Module streams](../../../ARCHITECTURE.md#1-modules-lua-libraries-backed-by-rust) and [list identity](../../../superpowers/specs/2026-12-18-perigee-design.md#lists).
3. **Read concurrently.** Share in-flight work per exact query and authorized partition. Support independent keys concurrently. On forced refresh advance that key’s generation. Discard stale successes and errors even if the owner remains live. Prevent a different query’s older row from overwriting a newer push via comparable server versions, including deletion markers. Without comparable versions, invalidate overlapping reads and obtain an authoritative snapshot. Keep prior good data visible during refresh. Bound idle entries by bytes and expiry. [Request guard](https://redux.js.org/toolkit/api/createAsyncThunk) and [cache lifetime](https://redux.js.org/toolkit/rtk-query/usage/cache-behavior).
4. **Write deliberately.** For reversible edits, maintain confirmed data plus pending intents keyed by operation ID. Serialize writes per conflict key in the repository across all screens, allowing independent keys to progress. Prefer absolute intents such as setting a flag. Apply the matching confirmation, remove only that overlay and reapply later intents. On rejection remove the failed intent. On timeout the server may still commit, so reconcile before retry unless the backend guarantees idempotency. Invalidate affected sorted or filtered queries. Require confirmation for consequential operations. [Mutation scopes](https://tanstack.com/query/latest/docs/framework/react/guides/mutations#mutation-scopes), [optimistic versions](https://www.apollographql.com/docs/react/performance/optimistic-ui) and [rollback races](https://redux.js.org/toolkit/rtk-query/usage/manual-cache-updates).
5. **Replay inputs.** Keep named event types, sequence, safe correlation IDs, timing and outcomes in a bounded diagnostic buffer. For deterministic tests, supply synthetic initial data, ordered events, effect results, subscription deliveries, IDs and manual time to the same pure transition. Replace I/O with a recorder. Assert requested commands, visible state and resulting UI ops. Redacted traces alone cannot reproduce field-dependent behavior. Never replay live writes or serialize handles. [Redux debugging](https://redux.js.org/usage/debugging), [Perigee test fakes](../../../ARCHITECTURE.md#layers) and [observability](../../../superpowers/specs/2026-12-18-perigee-design.md#observability).

#### Example of a shared Luau feature

Illustrative app code using the [planned Luau primitives](../../../superpowers/specs/2026-12-18-perigee-design.md#the-lua-side). The app adapter supplies a read-only ordered ID accessor, keyed record reads and an owner-bound command runner. Its repository publishes projected stars and pending status to both list and detail. The pure transition controls a confirmation panel. Its operation ID comes from the app runner and is recorded as input. No server record is copied into the panel.

```lua
local function update(panel, event)
    if event.kind == "choose" and panel.kind ~= "saving" then
        return { kind = "confirm", id = event.id }, nil
    elseif event.kind == "accept" and panel.kind == "confirm" then
        return { kind = "saving", id = panel.id, op = event.op },
            { kind = "setStar", id = panel.id, value = true, op = event.op }
    elseif event.kind == "result" and panel.kind == "saving"
        and event.op == panel.op then
        if event.ok then return { kind = "closed" }, nil end
        return { kind = "failed", id = panel.id, code = event.code }, nil
    end
    return panel, nil
end

local function newFeature(tasks, run, nextId)
    local panel = signal({ kind = "closed" })
    local function send(event)
        local nextPanel, command = update(panel(), event)
        panel(nextPanel)
        if command then run(command, send) end
    end
    return {
        ids = tasks.ids,
        star = function(id)
            local row = tasks.read(id)
            if not row then return "Unavailable" end
            if row.pending then return "Saving…" end
            return if row.starred then "Starred" else "Star"
        end,
        panelKind = function() return panel().kind end,
        choose = function(id) send({ kind = "choose", id = id }) end,
        accept = function() send({ kind = "accept", op = nextId() }) end,
    }
end
```

A row binds its label with `function() return feature.star(item().id) end` and reads the current item again on press. The runner invokes the typed app module inside an owned task, maps failures to safe outcomes and delivers one terminal result after reconciliation. A duplicate acceptance while saving emits no second command. A late result for a different operation cannot close this panel. Test those cases plus two observers sharing one query, refresh B beating A, a push during optimistic editing, rejection after a later intent, and ordered stream overflow. [Elm commands](https://guide.elm-lang.org/effects/http), [request identity](https://redux.js.org/toolkit/api/createAsyncThunk) and [reactive list accessors](../../../superpowers/specs/2026-12-18-perigee-design.md#lists).

### Gaps

- The design leaves backend versioning, idempotency, read consistency, retention and cross-context sharing to apps. A client generation cannot prove which server write won. Where the backend offers no reliable reconciliation, prefer a pending indicator and confirmed results. The example is pseudocode, with app-specific adapter signatures and no benchmark. [Perigee plugin boundary](../../../ARCHITECTURE.md#the-extension-model).
