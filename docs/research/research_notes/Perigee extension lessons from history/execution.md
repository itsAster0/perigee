# Runtime and UI integration history

## Which promises survived and what broke?

### Takeaway

The most relevant precedent is Zed's GPUI/Tokio bridge. Explicit runtime injection worked, but the harder work was translating what cancellation and shutdown mean across libraries. Hyper illustrates how to migrate an SDK in steps.

### Cited Findings

- On November 15, 2023 Hyper 1.0 shipped with user-selectable runtime and I/O. Its guide separates integration via hyper::rt from the Tokio implementations in hyper-util. The 0.14 release line gained opt-in backports and deprecation warnings. The pooled client moved into a legacy utility adapter. Warnings could only cover APIs that had backports. This was a staged migration with a cost to API consumers. Runtime choice does not imply that no dependency anywhere in the compiled graph uses Tokio. [Release](https://seanmonstar.com/blog/hyper-v1/) · [Runtime guide](https://hyper.rs/guides/1/init/runtime/) · [Migration guide](https://hyper.rs/guides/1/upgrading/)
- In August 2025 RustSec recorded async-std's discontinuation. The maintainers considered their standard-library-shaped async API a successful demonstration but recommended concentrating maintenance on smol. This is a maintenance decision, not evidence that async-std was technically unworkable. [Advisory](https://rustsec.org/advisories/RUSTSEC-2025-0052.html) · [Maintainer statement](https://github.com/async-rs/async-std)
- December 15, 2025. Zed added init_from_handle so an app could supply a specific Tokio runtime to gpui_tokio. The two-worker default remained intact. The author explicitly considered and declined relying on whichever runtime happened to be current at initialization. [Zed commit 158ebdc](https://github.com/zed-industries/zed/commit/158ebdc5803f9f69dfbfddcd216f04e5bc6001d9)
- April 14, 2026. Zed fixed a Windows crash on exit. The maintainers reported 106 events across 85 users. During runtime teardown, WASI code interpreted a cancelled Tokio child as a panic. Zed changed disposal of its owned runtime to shutdown_background. This is an incident in a specific adapter stack. Tokio documents that background shutdown can leave work running. Copying that call as the entire service shutdown strategy would fail to guarantee cleanup. [Zed fix 101083e](https://github.com/zed-industries/zed/commit/101083e7f9c92c52464551d3f888dfa5894b44e8) · [Tokio shutdown](https://docs.rs/tokio/latest/tokio/runtime/struct.Runtime.html)
- Dropping a GPUI Task normally cancels work. Dropping a Tokio JoinHandle detaches it. Zed explicitly bridges those semantics with an abort guard. A started Tokio blocking job cannot be aborted this way. [GPUI task](https://docs.rs/gpui/latest/gpui/struct.Task.html) · [Tokio join](https://docs.rs/tokio/latest/tokio/task/struct.JoinHandle.html) · [Zed bridge](https://github.com/zed-industries/zed/blob/a873cf402c8d5ffa13ab54efd29ccd4df59c7e46/crates/gpui_tokio/src/gpui_tokio.rs) · [Tokio blocking](https://docs.rs/tokio/latest/tokio/task/fn.spawn_blocking.html)
- Tauri documents a Windows deadlock when creating webview windows from synchronous commands or handlers. An August 2026 user report describes a different possible cycle even with async commands, when a worker holds a lock while waiting on a UI getter and a UI callback needs that lock. Treat the latter as a reported diagnosis, not a verified platform-wide bug. [Tauri API](https://docs.rs/tauri/latest/tauri/webview/struct.WebviewWindowBuilder.html) · [Issue 15891](https://github.com/tauri-apps/tauri/issues/15891)

### Inferences

- Offer a small adapter package for each ecosystem. Provide a working default and explicit injection. Preserve the old public API through the transition where practical, then test an independently versioned downstream package on both versions. Publish which changes require rebuilding, updating generated bindings or upgrading a provider.
- Use owned messages and asynchronous responses between UI, engine and services. Snapshot inputs under locks and release the locks before calling foreign code. A background thread alone cannot resolve a synchronous call cycle.

### Gaps

- The Zed figures come from the commit, without independent access to telemetry. They establish a real maintenance cost, not an expected failure rate for Perigee.

## What should Perigee prove with Iroh and GPUI?

### Takeaway

Make one public asynchronous completion contract and prove that replacing the GUI leaves service lifetime untouched. Keep the engine driver private until a second production requirement justifies exposing it.

### Cited Findings

- Iroh's router launches its loop through n0-future, whose native task implementation reexports Tokio spawn. Router shutdown waits for protocol handlers and calls endpoint close. A Tokio handle does not keep the runtime alive. [Router source](https://docs.rs/iroh/latest/src/iroh/protocol.rs.html) · [Task source](https://docs.rs/n0-future/latest/src/n0_future/task.rs.html) · [Shutdown](https://docs.rs/iroh/latest/iroh/protocol/struct.Router.html#method.shutdown) · [Runtime sharing](https://docs.rs/tokio/latest/tokio/runtime/struct.Runtime.html)
- Perigee's design research already proposes typed factory injection, separate service and context ownership and a one-use deferred reply. [Runtime report](../../reports/Perigee%20runtime%20and%20extensibility.md)

### Inferences

- First exercise the existing pending-job API. If external waits consume a worker, add a deferred reply with capacity reserved before admission. Deliver only on a subsequent owner turn, including synchronous adapter completions. A response token settles the caller once. A separate job-exit guard releases actual work capacity when the task has terminated. Distinguish cancellation, refusal, runtime loss and panic. Never equate local cancellation with a peer rejecting a write.
- Start the Iroh router on a compatible active Tokio runtime inside the service adapter. Prefer an injected service client, then offer an explicit borrowed runtime or lazy owned default. Give the session control of the router. Each screen receives only a scoped subscription. On logout revoke delivery first, drain owned handlers, await router shutdown away from UI, then shut down owned runtime resources. Never stop another owner's shared router.
- Run the same script and fake service headless and under GPUI first. Replace only the service with two local Iroh peers. Then change only runtime ownership. Test two mounts, drop one while sending, revoke the second, replace the session, deliver an old reply, shut down during a pending request and exercise a borrowed runtime with unrelated work afterward. Also terminate the borrowed runtime early. Assert no stale delivery, one caller outcome, no replay, no leaked permit and continued UI progress. A deliberately blocked native job must stay charged after timeout until released. Check minimal dependency graphs in separate builds. Expose an executor adapter only after actual host needs exceed client injection.

### Gaps

- No Perigee integration ran. The current upstream sources are version-sensitive. Pin versions when prototyping and measure allocations, latency, thread count, download delta and idle CPU before claiming low overhead.
