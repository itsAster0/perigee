# Use scoped Luau signals in Perigee

**Use fine-grained Luau signals for the UI, grouped into small feature stores with private setters and named actions.** Give each component, route or shared feature its own lifetime within the graph. Use a pure reducer when the meaning of an action depends on what is already in flight. Let an app repository behind a Rust module own shared records and writes, while Compose and later SwiftUI own live interaction. This lets a card change its label without rebuilding the screen and lets a save outlive the row that triggered it. Perigee already specifies run-once components, signals and owned resources. The plan adopts these conventions. Performance and correctness still need testing ([project status](../../../AGENTS.md), [Luau design](../../superpowers/specs/2026-12-18-perigee-design.md#the-lua-side), [execution model](../../ARCHITECTURE.md#execution-and-ownership)).

## A signal read should update one binding

A signal stores a value and remembers which computations read it. A computed value derives an answer from those reads. An effect sends a result somewhere, such as a native text property. **Where the read happens determines what can change.** A component runs once, so reading a count while building its initial table captures a snapshot. Passing a getter lets Perigee track the read each time it evaluates that property, as in Solid ([Solid reactivity](https://docs.solidjs.com/concepts/reactivity/)). The prop schema must distinguish a getter from an event handler, which runs only when the event arrives ([component contract](../../superpowers/specs/2026-12-18-perigee-design.md#the-lua-side), [Task 10](../../superpowers/plans/2026-12-18-m1-cards.md#task-10-luastd-runtime-and-luau-ui-bindings)).

The examples use proposed Luau syntax with the standard library names already in scope. They illustrate contracts and have not been run. Start with a route that lets the reader select a card. The route creates this store once and passes it to the header and rows.

```luau
local function newSelection()
    local selected, setSelected = signal(nil :: number?)
    local title = computed(function()
        local id = selected()
        return if id == nil then "Cards" else "Card " .. tostring(id)
    end)
    return {
        title = title,
        pick = function(id: number) setSelected(id) end,
        clear = function() setSelected(nil) end,
    }
end

local function Header(selection)
    return View {
        Text { text = selection.title },
        Button { label = "Clear", on_press = selection.clear },
    }
end

local function CardRow(item, selection)
    return Button {
        label = function() return item().title end,
        on_press = function() selection.pick(item().id) end,
    }
end
```

Selecting card 17 changes the header text. No row reads the selection while drawing. The handler reads the current item on press, after the engine has checked that the event belongs to this binding. A keyed reorder should move existing nodes, and replacing card 17 with a newer version should update the existing item accessor. A row recycled for card 18 needs a new binding generation. Reading the latest item alone would turn a delayed press for 17 into an action on 18 ([list identity](../../superpowers/specs/2026-12-18-perigee-design.md#lists), [event checks](../../superpowers/specs/2026-12-18-perigee-design.md#engine--native-protocol)).

Adapt the reference app’s graph in Luau so dependency tracking stays beside the closures it observes. Moving the graph into Rust would require coordinating these reads across the VM boundary. A write marks direct readers dirty and downstream readers for checking. When an effect needs a computed value, the graph refreshes its dependencies first, skipping the effect if its inputs stayed equal. Rebuild dependencies on each run so a branch that stops reading a source stops receiving its updates. Rust can then lay out dirty nodes and send changed properties and rectangles after the effects settle (the reference app’s graph in `rust/app-script/src/ui/reactive.luau` lines 36–137, [layout](../../superpowers/specs/2026-12-18-perigee-design.md#layout-and-measurement)).

Use separate getters and setters. The [Luau analyzer probes](Luau%20developer%20experience%20for%20Perigee.md#two-small-tool-probes-change-the-public-contract) found ambiguous reads with the single-function API for nullable values. Require exactly one setter argument so `setSelected(nil)` clears and `setSelected()` fails. Keep raw equality and replace every changed table along a modified path. Mutating a child and writing back the same outer table can leave a cached answer stale. Luau’s table cloning is shallow. Fusion treats an ordinary mutable table as changed when written back ([Fusion comparison](https://github.com/dphfox/Fusion/blob/main/src/Utility/isSimilar.luau#L12-L26)). Explicit replacement gives Perigee readers stable snapshots at the price of copying ([Vide sources](https://centau.github.io/vide/api/reactivity-core.html), the reference app’s setter in `rust/app-script/src/ui/reactive.luau` lines 192–216, [Luau tables](https://luau.org/library/#table-library)).

Wrap each event and task resumption in a synchronous `batch`. Reads see writes immediately, including refreshed computed values. Queue effects, including first runs, until the outer batch exits. Run them in creation order with a cap on feedback rounds. Give each run a child scope and run its `on_cleanup` callbacks once before rerun or disposal. Let `untrack` suppress dependency collection while preserving ownership and the ban on writes in a computed. Keep suspension inside owned tasks so another callback cannot inherit a suspended listener or batch ([Preact batching](https://preactjs.com/guide/v10/signals/), [Vide scopes](https://centau.github.io/vide/api/reactivity-core.html), [planned primitives](../../superpowers/plans/2026-12-18-m1-cards.md#task-10-luastd-runtime-and-luau-ui-bindings)).

**Batching controls timing.** If a batch raises an error, earlier signal writes remain visible. Stage UI operations separately so `Catch` can discard a failed subtree, dispose its effects and still drain healthy siblings in the same turn. The existing the reference app scheduler requeues later effects and raises immediately. Its test trace skips the healthy reader’s update at 2. Port the algorithm with a new regression test for this case (the reference app scheduler in `rust/app-script/src/ui/reactive.luau` lines 143–182, the reference app recovery trace in `rust/app-script/tests/reactive.rs` lines 154–175, [failure policy](../../superpowers/plans/2026-12-18-m1-cards.md#review-focus)).

## A feature store needs a reducer only when order matters

Put a draft in the component that edits it, selection in the nearest owner shared by the rows and header, and state that must survive recycling above the row, keyed by route instance and item ID. Pass the store explicitly. Two visits to the same detail route can have independent drafts while reading the same saved record. An app repository can serve multiple authorized contexts, each with its own module instance and Luau graph ([navigation](../../superpowers/specs/2026-12-18-perigee-design.md#navigation), [module scope](../../ARCHITECTURE.md#1-modules-lua-libraries-backed-by-rust)).

The alternatives solve different parts of this problem. A Redux-style store makes action history and replay attractive when many features react to the same event. It also needs a way to subscribe bindings to slices of the root state. A Zustand-style adapter works well for an existing external store, though its subscriber evaluates the selector before comparing results. A broad update can therefore run many selectors even if no view changes. XState can tie an invoked actor to entry and exit from a workflow state. That becomes useful for nested approvals or cancellation, at the cost of integrating another scheduler with owner disposal ([Redux debugging](https://redux.js.org/usage/debugging), [Zustand selector](https://github.com/pmndrs/zustand/blob/main/src/middleware/subscribeWithSelector.ts#L49-L57), [XState invocation](https://stately.ai/docs/xstate/v5/invoke)).

Borrow Elm’s **next state plus command** for a save panel. A second tap while saving must do nothing. An old reply must leave a newer attempt alone. Both rules fit in a pure function that tests can call without a renderer, clock or network ([Elm HTTP](https://guide.elm-lang.org/effects/http), [request identity](https://redux.js.org/toolkit/api/createAsyncThunk)).

```luau
local function update(panel, event)
    if event.kind == "save" and (panel.kind == "idle" or panel.kind == "failed") then
        return { kind = "saving", op = event.op, id = event.id },
            { kind = "setSaved", id = event.id, value = true,
              expected = event.version, op = event.op }
    end
    if event.kind == "result" and (panel.kind == "saving" or panel.kind == "unknown")
        and event.op == panel.op then
        if event.outcome == "confirmed" then return { kind = "idle" }, nil end
        if event.outcome == "not_sent" or event.outcome == "rejected" then
            return { kind = "failed", id = panel.id, code = event.code }, nil
        end
        return { kind = "unknown", op = panel.op, id = panel.id }, nil
    end
    return panel, nil
end

local function newSavePanel(run, nextId)
    local panel, setPanel = signal({ kind = "idle" })
    local function send(event)
        local state, command = update(panel(), event)
        setPanel(state)
        if command then run(command, send) end
    end
    return {
        status = function() return panel().kind end,
        save = function(card)
            send({ kind = "save", id = card.id,
                   version = card.version, op = nextId() })
        end,
    }
end
```

A small test exercises both races without performing a save.

```luau
local tap = { kind = "save", id = 17, version = 8, op = "C" }
local busy, command = update({ kind = "idle" }, tap)
assert(command.op == "C" and command.expected == 8)

local again, duplicate = update(busy, {
    kind = "save", id = 17, version = 8, op = "D",
})
assert(again == busy and duplicate == nil)
assert(update(busy, { kind = "result", op = "B", outcome = "confirmed" }) == busy)
local pending = update(busy, { kind = "result", op = "C", outcome = "unknown" })
local blocked, resend = update(pending, tap)
assert(blocked == pending and resend == nil)
assert(update(pending, { kind = "result", op = "C", outcome = "confirmed" }).kind == "idle")
local refused = update(busy, { kind = "result", op = "C", outcome = "not_sent" })
local _, retry = update(refused, { kind = "save", id = 17, version = 8, op = "D" })
assert(retry.op == "D")
```

The app supplies `nextId` and `run`. A detail route creates `local panel = newSavePanel(run, nextId)` and its button calls `panel.save(item())`. The runner starts an owned task, invokes the typed module and delivers outcomes for the same operation. An [unknown outcome](Error%20handling%20and%20recovery%20for%20Perigee.md#a-timeout-cannot-tell-you-whether-a-write-committed) blocks another save until the repository reconciles it. The repository enforces this across panel resets and remounts. Once the repository accepts a durable write, it tracks that operation even if the panel’s task is cancelled. The panel permits one active operation. Other panels can act independently. The record’s saved flag comes from the repository, so closing the panel cannot undo a confirmed save. This is a sample app workflow beyond the local Cards milestone ([async module contract](../../ARCHITECTURE.md#1-modules-lua-libraries-backed-by-rust), [milestone scope](../../superpowers/plans/2026-12-18-m1-cards.md#pre-flight-rulings)).

## Live data needs separate rules for snapshots and events

For M1, drive Cards with the planned read-only mount input. For independent readers later, subscribe through a public app module. Choose one path per fact. Register the subscriber and take its initial versioned snapshot atomically, or subscribe first and reread, ignoring older deliveries. Otherwise a change between the first read and registration can disappear permanently ([Cards host](../../superpowers/plans/2026-12-18-m1-cards.md#task-15-the-cards-sample-desktop-and-android), [subscription plan](../../superpowers/plans/2026-12-18-m1-cards.md#task-19-owner-bound-subscriptions)).

Share work by authorized account, endpoint and canonical arguments. Keep the last good result visible during refresh and expire idle results under a byte limit. For independent pages, caching complete query results is sufficient. When list and detail share editable cards, index compatible records by stable ID and keep each query’s ordering separately. A summary containing only a title must preserve detail fields it omitted ([RTK Query cache behavior](https://redux.js.org/toolkit/rtk-query/usage/cache-behavior), [entity adapter](https://redux.js.org/toolkit/api/createEntityAdapter)).

Send a bounded window in one subscription. Reconcile its ordered IDs and changed records in a single batch. Keep stable read accessors for observed IDs, handle deletion explicitly and release unused entries. A complete snapshot can replace an older one. An isolated patch cannot. Require a matching base version for patches and request a fresh snapshot after a gap ([module delivery](../../ARCHITECTURE.md#1-modules-lua-libraries-backed-by-rust), [window limits](../../superpowers/specs/2026-12-18-perigee-design.md#lists)).

For example, let a Luau helper `watch` register a snapshot reader and return a disconnect function. It queues deliveries on the engine thread and invalidates queued callbacks on disconnect. Changing the filter reruns the effect and retires the previous reader. Reading the diagnostic label with `untrack` keeps a label change from restarting the query.

```luau
local function followCards(filter, debugLabel, watch, applyWindow)
    return effect(function()
        local key = filter()
        local label = untrack(debugLabel)
        local disconnect = watch(key, label, function(window)
            batch(function() applyWindow(window) end)
        end)
        on_cleanup(disconnect)
    end)
end
```

**An ordered queue can still lose events at the final signal.** If two identical actions arrive in one batch, a deduplicated effect might see one. Kotlin’s StateFlow illustrates the same distinction between current state and event history. Specify one callback per ordered item or deliver explicit ordered batches to a consumer that processes every entry. Keep the signal for initial, value, error and closed status. Bound bytes and items, apply backpressure off the UI thread or terminate visibly on overflow. A fresh snapshot can recover a label. It cannot recreate a missed action ([StateFlow](https://kotlinlang.org/api/kotlinx.coroutines/kotlinx-coroutines-core/kotlinx.coroutines.flow/-state-flow/), [Task 19](../../superpowers/plans/2026-12-18-m1-cards.md#task-19-owner-bound-subscriptions)).

Three independent checks prevent stale data. A **query generation** discards both success and failure from refresh A once refresh B supersedes it. A **record version** stops a late list result at version 8 from overwriting a detail update or deletion at 9. An **operation ID** tells the repository which pending save to resolve. Without comparable server versions, invalidate overlapping reads and fetch an authoritative snapshot. Client arrival order cannot establish which server write won ([request guards](https://redux.js.org/toolkit/api/createAsyncThunk), [cache invalidation](https://redux.js.org/toolkit/rtk-query/usage/manual-cache-updates)).

For card 17, send “set saved to true” with expected version 8 and operation C. Serialize conflicting writes per card across screens. If the server supports version checks, a concurrent edit can produce a conflict and refresh. For reversible changes, show pending intents over confirmed data. On rejection, remove only C and reapply later intents. Reversing an old patch can erase later work. A timeout leaves the outcome unknown, so reconcile before retrying unless the service deduplicates C. Show consequential changes only after confirmation ([Apollo optimistic versions](https://www.apollographql.com/docs/react/performance/optimistic-ui), [rollback races](https://redux.js.org/toolkit/rtk-query/usage/manual-cache-updates), [mutation scopes](https://tanstack.com/query/latest/docs/framework/react/guides/mutations#mutation-scopes)).

## Native controls keep working while Luau stalls

Rust owns the tree, layout, permissions and delivery checks. Validate a batch’s surface, mount, renderer attachment, base revision, environment and references before publishing one coherent revision on the UI thread. Use per-node Compose state and later SwiftUI observable nodes. Guard against listener reentry during publication. Acknowledge application separately from presentation. Repair a confirmed gap once with a full snapshot. Re-acknowledge a verified duplicate on the same attachment without reapplying it. Check presses against mount, renderer attachment, binding and sequence. An unrelated revision change leaves the press valid, while a coordinate-sensitive event also needs matching geometry ([wire protocol](../../superpowers/specs/2026-12-18-perigee-design.md#engine--native-protocol), [renderers](../../superpowers/specs/2026-12-18-perigee-design.md#renderers)).

Native owns cursor, composition, undo, focus and motion. Send committed edits with editor identity, sequence and UTF-16 offsets. Convert ranges against the matching text and reject invalid boundaries. If edit 42 arrives before a clear based on 41, reject the clear and resynchronize. Defer replacements during composition and check again afterward. Keep the focused row pinned. Publish dismissal policy before a back gesture and reconcile exactly one commit or cancel per transition token ([interaction](../../superpowers/specs/2026-12-18-perigee-design.md#interaction-ownership), [Compose text fields](https://developer.android.com/develop/ui/compose/text/user-input), [navigation](../../superpowers/specs/2026-12-18-perigee-design.md#navigation)).

For Android rotation, retain the live mount in the host when possible. Disconnect the old activity and issue a fresh attachment token to the replacement renderer. Send its environment and a full snapshot. Reject acknowledgements from the old attachment even if the mount survived. On actual disposal, retire delivery tokens first, cancel producers once and release queued data. Check context generation, owner, subscription or task ID, grant epoch and applicable mount generation again before entering Luau ([Android state saving](https://developer.android.com/develop/ui/compose/state-saving), [execution lifetimes](../../ARCHITECTURE.md#execution-and-ownership), [delivery checks](../../ARCHITECTURE.md#1-modules-lua-libraries-backed-by-rust)).

Process death requires fresh identities. Save small, versioned, non-sensitive route names and parameters per account and scene on background. Validate them against the active pack and permissions on restore, fall back to a valid root and reload records. Keep durable drafts and unresolved writes in app storage. Never restore handles, gestures or tasks. On logout hide the old surface and invalidate the session before reconnecting, even for a return to the same account. A headless job can update the repository under its own authority without gaining a surface or access to a live UI graph ([restoration](../../superpowers/specs/2026-12-18-perigee-design.md#navigation), [headless contexts](../../ARCHITECTURE.md#native-integrations), [SwiftUI scene storage](https://developer.apple.com/documentation/swiftui/scenestorage)).

## Make correctness and cost measurable before expanding the API

Use the existing milestones as decision points. The stress counts below are proposed test inputs. **No Perigee benchmark results exist yet** ([project status](../../../AGENTS.md), [exit gates](../../superpowers/specs/2026-12-18-perigee-design.md#milestones-and-exit-gates)).

| Gate | Evidence required |
|---|---|
| M0 and M1 | Set thresholds against plain Compose first. Compare against an empty engine and Perigee rendering the same 200 cards updating every 500 ms. Require one counter `Set`, keyed moves, a single settled result when two derived values share an input, healthy sibling recovery and convergence after lost batches or rotation under stall ([baseline](../../superpowers/plans/2026-12-18-m1-cards.md#task-4-reference-app-and-benchmark-procedure), [graph tests](../../superpowers/plans/2026-12-18-m1-cards.md#task-10-luastd-runtime-and-luau-ui-bindings)). |
| M1.5 | Pause a subscriber across 10,000 snapshots. Require latest convergence. Send 100 equal-valued ordered events in one turn. Require every item in order or visible overflow. After 1,000 mount cycles, require zero retired listeners or jobs after drain ([subscriptions](../../superpowers/plans/2026-12-18-m1-cards.md#task-19-owner-bound-subscriptions)). |
| M2 through M4 | Stall Luau during Japanese composition, emoji deletion, a fling and cancelled back. Inject a stale row press and kill the process after a save commits. Require intact text, correct focus, no misdirected action or duplicate save, and no stale account data. Repeat relevant checks with TalkBack and later VoiceOver ([interaction tests](../../superpowers/specs/2026-12-18-perigee-design.md#testing), [application gates](../../superpowers/specs/2026-12-18-perigee-design.md#milestones-and-exit-gates)). |

Test the performance hypothesis directly. Compare keyed signals and broad selectors on a single edit, reorder and bulk replacement. Count evaluations, allocations, retained entries, bridge bytes and recompositions. Trace median, p95 and p99 input-to-presentation time on the emulator and later simulator. A single `Set` can conceal a full-window scan. Replay synthetic inputs, IDs, completions and manual time through a fake runner and assert both commands and UI operations. Keep field values out of production traces and never replay live writes ([observability](../../superpowers/specs/2026-12-18-perigee-design.md#observability), [testing limits](../../superpowers/specs/2026-12-18-perigee-design.md#testing)).

## Conclusion

Test both delivery modes in the external plugin fixture before real services depend on them. A reader may skip intermediate snapshots. An ordered consumer must receive every item or a visible failure. Keep the store factory and reducer in sample code until multiple applications need the same abstraction. Defer deep proxies, custom equality, a general actor runtime and engine-level caching. If the first benchmark shows that processing incoming snapshots dominates the work, improve the app’s projection before changing how every component reads state.
