# Perigee application workflows

## How should real screens read and stay correct?

### Takeaway

Make it possible to write a screen with one typed import per dependency, plain Luau functions, a read accessor for changing data and a named action for each user intent. Keep screen state scoped to its route and give the app repository ownership of shared records. The strongest test is whether an attendance author can delete duplicated types, resource accounting and cache orchestration without losing behavior.

### Cited Findings

- The current vitapmate attendance script already starts in strict mode. Its own comment identifies untyped import as the reason for a 44-line block including local declarations and the import at lines 6–49. Lines 78–82 also calculate a widget budget. The shared module already exports course, projection and summary types. Strict mode alone does not fix a broken module boundary. Existing screen (`scripts/screens/attendance.luau#L6`) and [shared declarations](https://github.com/itsAster0/vitap-mate/blob/601870496ab624ed32b185b3ecce4d4d803a64e0/scripts/shared/attendance.luau#L6).
- The Compose screen observes one page, keeps filter and selected course key locally, shows an empty state, and schedules background history reconciliation after subsequent fresh summaries when insights are enabled. It looks up the sheet by key and lists rows by course key. The script distinguishes reported values with Insights disabled from calculated advice with Insights enabled. AttendanceScreen.kt lines 40–70, 117–135, 153 (`features/attendance/src/vitapmate/features/attendance/AttendanceScreen.kt#L40`), current Luau presentation lines 109–135 (`scripts/screens/attendance.luau#L109`).
- Rust has separate cache, fetch, detail and history reconciliation entry points. The app refresh contract joins concurrent requests and differentiates failure with existing data from failure without data. Rust computes projections and derives keys using code plus course type. [vmate-core/src/pages/attendance.rs lines 21–42, 63–121](https://github.com/itsAster0/vitap-mate/blob/601870496ab624ed32b185b3ecce4d4d803a64e0/rust/vmate-core/src/pages/attendance.rs#L21), [Page.kt lines 105–113](https://github.com/itsAster0/vitap-mate/blob/601870496ab624ed32b185b3ecce4d4d803a64e0/core/src/vitapmate/data/Page.kt#L105), [vtop-analytics/src/records/attendance.rs lines 255–297 and 491](https://github.com/itsAster0/vitap-mate/blob/601870496ab624ed32b185b3ecce4d4d803a64e0/rust/vtop-analytics/src/records/attendance.rs#L255).
- Perigee plans single-run component functions, getter props, distinct events, scoped stores and trusted mount input, then subscription-backed modules. The plan explicitly tests keyed moves, stale handlers, equal presses and fallback failure. [Luau surface](../../../superpowers/specs/2026-12-18-perigee-design.md#the-lua-side), [task 10](../../../superpowers/plans/2026-12-18-m1-cards.md#task-10-luastd-runtime-and-luau-ui-bindings), [task 12](../../../superpowers/plans/2026-12-18-m1-cards.md#task-12-perigee-core), [previous research](../../reports/State%20management%20for%20Perigee.md#live-data-needs-separate-rules-for-snapshots-and-events).
- Compose's lazy lists support stable keys to retain item identity through changes. Its navigation guide recommends sending an identifier and resolving data at the destination. Its text state documentation distinguishes initialization from later edits. Perigee separately specifies native ownership of composition, cursor, undo and selection, with sequenced replacements. [Item keys](https://developer.android.com/develop/ui/compose/lists#item-keys), [navigation arguments](https://developer.android.com/guide/navigation/use-graph/pass-data), [text field state](https://developer.android.com/develop/ui/compose/text/user-input), [Perigee interaction spec](../../../superpowers/specs/2026-12-18-perigee-design.md#interaction-ownership).
- The Compose team recommends explicit dependencies and warns implicit providers can make testing harder. Composition-scoped tasks can be cancelled on exit or key changes. Android repository guidance recommends one authoritative source per repository. These are transferable design principles even though Compose's execution model differs. [CompositionLocal](https://developer.android.com/develop/ui/compose/compositionlocal), [effects](https://developer.android.com/develop/ui/compose/side-effects), [data layer](https://developer.android.com/topic/architecture/data-layer).
- Perigee's module design requires a grant check at import, invocation and delivery. Required imports are checked before mount. Optional imports have a read-only capability query. Initial reads and registration must avoid lost changes. Ordered callbacks retain even equal items, state subscriptions may replace complete snapshots and stale tokens must be retired. [Public module behavior](../../../ARCHITECTURE.md#1-modules-lua-libraries-backed-by-rust), [application data](../../../ARCHITECTURE.md#application-data).

### Inferences

- **Proposed syntax, unimplemented, not analyzer-tested here.** These are excerpts with imports and helper bodies omitted. The getter/setter pair differs from the current design's overloaded signal. Named children are an option. Align spelling with the report's selected API. Use the same shape for For and List item access. Key functions consume a snapshot, rows get a read accessor. A binding reads it when displayed or pressed. The engine must first validate the event's binding generation, so a late tap cannot target a replacement. Reject duplicate keys with a call-site diagnostic. Reordering should move nodes. A new record with the same key must update the existing getter.
- **Todo, M2 sketch.** A route owns the draft and a feature store owns the list. Inject the store and a narrow navigation callback once, not the whole application. To avoid an editor clearing a newer edit, the editor's submit action carries the committed text and sequence. A clear is a native operation conditional on that revision, deferred during composition. Do not resend a text signal to native on every keystroke. The example assumes local synchronous acceptance, e.g. inserting a provisional item into an in-memory store. For durable writes use an explicit pending/error result and retain the draft until acceptance.

```luau
local function Todos(p: TodoProps)
    local draft, setDraft = signal("")
    return View { children = {
        TextInput {
            on_change = function(edit) setDraft(edit.text) end,
            on_submit = function(edit)
                if p.todos.add(edit.text) then
                    edit.clear_if_current()
                end
            end,
        },
        Text { text = function() return tostring(#draft()) .. " bytes" end },
        For {
            each = p.todos.items,
            key = function(todo) return todo.id end,
            render = function(todo)
                return Button {
                    label = function() return todo().title end,
                    on_press = function() p.open(todo().id) end,
                }
            end,
        },
    } }
end
```

For the final version consider replacing the byte counter with a validation hint such as `if draft() == "" then "Enter a task" else "Press return to add"`. Bytes are not user-visible character counts. `edit.clear_if_current` would be a Luau SDK wrapper around a typed editor command carrying identity and sequence, not a function serialized on the wire. The editor sends an accepted programmatic change back through the usual event path. If this is too much API, remove clearing from the sketch and explain the required behavior. App code implements p.open via nav.push("todo", { id = id }). Store functions are plain closures called with dot syntax. For a real asynchronous save, a route-owned task awaits the result inside a fresh batch on resume, checks the operation ID and updates only the matching draft. Ordering and retry policy live in a reducer. The repository owns accepted durable work after navigation away.
- **Attendance, M3 sketch.** Generate types for the public `@app/attendance` module's authorized surface. Have the app compose a local typed adapter once at the route, in tests pass a fake. Below `source.watch` is an illustrative app helper that returns state getters and an action, owns a single subscription, and registers the disconnect with the current owner. `AttendancePage` is an app component rendering loading, empty, failed, ready and stale states, with lazy body construction. No app-specific engine API.

```luau
local function Attendance(p: AttendanceProps)
    local page = p.source.watch()
    local selected, setSelected = signal(nil :: string?)
    return AttendancePage {
        status = page.status,
        on_refresh = page.refresh,
        selected_key = selected,
        on_dismiss = function() setSelected(nil) end,
        body = function()
            return List {
                each = page.courses,
                key = function(c) return c.key end,
                render = function(course)
                    return Button {
                        label = function() return course().display_label end,
                        on_press = function() setSelected(course().key) end,
                    }
                end,
            }
        end,
    }
end
```

- `display_label` is a proposed app view model field, not a field of the existing Rust model. Include a distinct course name, kind and percentage in a single accessible label. Keep percentages, plans, insights restrictions, cache and history reconciliation in the app's Rust code. Give the sheet the same page view or inject a resolver and derive current detail by key. Dismiss if the course disappears. Use an account and semester scope around course keys. Switch accounts with a fresh context, invalidate old deliveries and never show another account's cache. Refreshing and stale states must retain the same ready subtree and scroll position. Failure without data presents a retry. Access loss is different from a stale network result, hide protected data and stop work. Validate with theory and lab entries that share the same course code.
- **Explicit dependencies first.** The app composition root imports the module or chooses a fake, constructs a matching screen dependency, and supplies only getters and actions to children. Introduce implicit context only after repetition for ambient values like theme or locale, with defaults and the same access in tests. A feature query is a capability hint, never permission. Optional missing modules choose an app fallback before requiring. A denied call or later revocation must work even when availability still says installed. Host fallback may be native if a required module fails to mount. Separate protected-data loss from a recoverable network error.
- **No infrastructure per row.** Share an authorized window subscription and stable ID readers. Reserve callbacks for ordered presses and one-off actions. Coalesce only eligible state. On argument changes retire the previous reader and discard late results by generation. Owner-bound cleanup must run once on disposal, including after exceptions. Avoid subscription in computed readers, listeners in every row, broad source capture in effects and per-frame Luau. M1 should first prove the same view contract using a single read-only host input and app-owned fakes.

### Gaps

- The repo is plans only. The proposed helpers, method names, editor event fields and typed source are unimplemented. Exact annual performance, editor support, inference for generic callbacks and memory costs need proof. The attendance example stress-tests the framework and does not constitute a commitment to choose attendance as M3's pilot. [Current status](../../../../AGENTS.md), [milestones](../../../superpowers/specs/2026-12-18-perigee-design.md#milestones-and-exit-gates).

## What should the edit, debug and test loop guarantee?

### Takeaway

Build diagnostics, deterministic headless runs and a safe remount first. Explicitly distinguish a code remount that resets Luau state from a rotation that keeps it. Test app behavior with a fake source and verify native focus and typing separately.

### Cited Findings

- React Native Fast Refresh blocks execution of syntactically invalid modules and resumes after a fix. Preservation depends on component and module shapes, with a remount escape hatch. Flutter distinguishes stateful reload, state-discarding restart and full rebuild. React Native's debug UI reports source locations and is disabled in release. [Fast Refresh](https://reactnative.dev/docs/fast-refresh), [Flutter reload](https://docs.flutter.dev/tools/hot-reload), [React Native debugging](https://reactnative.dev/docs/debugging).
- Compose tests exercise semantics also used by accessibility. Android guidance pairs automation with manual assistive technology testing. [Compose testing semantics](https://developer.android.com/develop/ui/compose/testing/semantics), [accessibility checks](https://developer.android.com/develop/ui/compose/accessibility/testing).
- Perigee plans `perigee generate --check` for descriptor drift, `perigee check` for Luau, `perigee test` for headless runs, M2 `perigee dev` for remount through a debug WebSocket and a developer inspector. Snapshot checks use injected time and measurement. M1 explicitly verifies attachment changes, TalkBack and measured performance separately. [Pack tooling](../../../superpowers/specs/2026-12-18-perigee-design.md#packs-modular), [observability](../../../superpowers/specs/2026-12-18-perigee-design.md#observability), [task 15](../../../superpowers/plans/2026-12-18-m1-cards.md#task-15-the-cards-sample-desktop-and-android), [task 16](../../../superpowers/plans/2026-12-18-m1-cards.md#task-16-gates-parity-stalls-accessibility-baseline).

### Inferences

- **M1**. Use one synthetic fixture from CLI test to Android diagnostics. Check generated declarations and analyzer output against the same sources, drive Cards with manual time, assert a press updates one logical binding, a reorder preserves identity, an old handler is ignored, and a thrown binding leaves healthy siblings live. Keep ops and rects snapshots for engine regression tests. For app tests expose label/role/action queries backed by semantics, with stable explicit test IDs when labels repeat. Run native TalkBack, text parity, stall and rotation tests separately. A fake measurer cannot certify them.
- **M1.5**. Replace the module with a fake of the same type and simulate duplicate ordered events, a patch gap, a delayed reply after disconnect, saturated queues and unmount. Verify cleanup once, no author-maintained cancellation table and no dropped equal action. No privileged APIs needed.
- **M2**. Validate candidate syntax, descriptor compatibility and imports before disposing a working mount. On failure leave it visible with a debug overlay marking it as the previous build. On success dispose the old graph, invalidate obsolete callbacks, create a fresh VM and surface, and show a brief state-reset indication. If new initialization fails after disposal, show a native error overlay and permit the next save, without promising automatic rollback. Retain app-owned caches only within the same authorized scope. Native changes require rebuild. A component error uses Catch, a failed fallback terminates the mount. Avoid state-preserving hot replacement until effects, listeners, editor instances and closure migration have tested semantics. Test invalid edit → fix → one current listener, old reply dropped, no duplicate writes. Test submit during composition, newer text before clear, and cancelled back without losing a dirty draft.
- **M3**. Run cached, empty, offline, stale, denied, missing optional module, logout and delayed previous-session cases. A synthetic page error goes to an app retry or fallback, not an engine panic. Assert Insights disabled never shows calculated advice, same-code courses remain distinct, and no UI rights survive grant revocation. No live writes in replay.
- **Diagnostic contract**. Example synthetic diagnostic `attendance.luau:24 · Attendance > CourseRow > Button.label · expected string, received number · provide a string getter`. Include source, component path, prop, expected shape, observed type, safe error code and actionable fix. Show in debug builds, deduplicate repeats. For stale deliveries expose a reason and count on demand. No student values, input data or secrets in logs, dumps or shared traces.

### Gaps

- Suggested semantic test API and debug overlay are proposals. No engine code, benchmarks or user tests were run here. Existing CLI scope should be confirmed before scheduling extra tools. [Plan](../../../superpowers/plans/2026-12-18-m1-cards.md).
