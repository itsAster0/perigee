# Renderer ports and upgrade costs

## Which interfaces survived and who paid for migration?

### Takeaway
A reusable application can coexist with significant port maintenance. Make compatible renderer selection cheap for application authors and support renderer authors with checks, release policy and real examples.

### Cited Findings
- React labels the reconciler package for custom renderers experimental. Its host configuration includes commitments around suspended commits and cancellation. React Three Fiber, a separately maintained renderer, pairs major 8 with React 18 and 9 with React 19. Its v9 compatibility guide records corrections to repeated listener attachment during suspension and warns about Strict Mode changes. This establishes a real lifecycle and upgrade burden without proving what caused each bug. [React reconciler package](https://github.com/facebook/react/blob/main/packages/react-reconciler/README.md), [Fiber version pairs](https://r3f.docs.pmnd.rs/getting-started/installation), [v9 migration](https://r3f.docs.pmnd.rs/tutorials/v9-migration-guide)
- React Native started Fabric in 2018 and had deployed it to the Facebook app by 2021. It shared rendering logic in C++, including view flattening originally specific to Android, generated checked host props and addressed visible jumps from asynchronous measurement in embedded views. Its team still acknowledges gaps documenting new platforms, maintained by partners and community members. [Fabric](https://reactnative.dev/architecture/fabric-renderer), [Out-of-tree platforms](https://reactnative.dev/docs/out-of-tree-platforms)
- React Native made the new architecture default in 0.76. Its 0.82 announcement on October 8, 2025 directed users to first validate on 0.81, the last release with the old option, and contact maintainers for incompatible dependencies. Microsoft's separately released React Native Windows lists 0.82 on March 16, 2026, over five months later. These are separate release trains. The gap alone does not establish a cause. [React Native migration instructions](https://reactnative.dev/blog/2025/10/08/react-native-0.82), [Microsoft RNW release history](https://microsoft.github.io/react-native-windows/support/)
- Flutter assigns surfaces, platform input, accessibility and event-loop integration to embedders. Its C embedder header specifies stable field offsets and enum values, size-prefixed structures and rules preserving function semantics. Graphics backend changes sit lower. Flutter 3.27 used Impeller by default on iOS and Android API 29+, with legacy OpenGL fallback on older Android or devices lacking Vulkan. The Impeller migration alone does not demonstrate toolkit interchangeability. [Flutter architecture](https://docs.flutter.dev/resources/architectural-overview), [embedder ABI rules](https://github.com/flutter/flutter/blob/master/engine/src/flutter/shell/platform/embedder/embedder.h), [Impeller rollout](https://docs.flutter.dev/perf/impeller)

### Inferences
- A renderer should consume validated, versioned UI data. Keep graph scheduling and internal structures private. Generate schema decoders, require capability and version checks, and publish sample renderer tests beside the interface. Make the build explain an incompatible component and name the provider before starting services.
- During experiments require matching protocol versions and label the SDK provisional. Before third-party adoption publish tested core/adapter pairs with maintainers, deprecation windows and an overlap release for verifying old and new implementations. Defer a stable dynamic binary ABI until separate binary distribution is necessary.

### Gaps
- Comparable engineering hours and direct causal attribution for the Windows release gap were unavailable.

## What should Perigee prove with a GPUI adapter?

### Takeaway
Run the same pack through two real UI implementations. Keep stable UI semantics and identify platform-specific work explicitly.

### Cited Findings
- The current [Perigee design](../../../superpowers/specs/2026-12-18-perigee-design.md#engine--native-protocol) assumes in-repo evolution of the renderer and engine, revisioned batches, placement, fresh attachment IDs, atomic commits and separate presentation. Desktop rendering is out of current scope. The [standalone report](../../reports/Perigee%20runtime%20and%20extensibility.md) keeps shared geometry and validation in Perigee and places measurement and control implementations outside it.
- GPUI 0.3.0 defines request_layout, prepaint (including hitboxes), paint, element identity across frames and accessibility hooks. Its site describes notification-driven rendering and experimental iOS support. [Element API](https://docs.rs/gpui/0.3.0/gpui/trait.Element.html), [GPUI](https://gpui.rs/)

### Inferences
- Start with one experimental external GPUI desktop host in a separate workspace once Cards exists and scope is explicitly expanded. Give GPUI a retained local mirror of the committed revision, notify on UI-thread publication and answer its native layout requests from agreed bounds. GPUI may still perform local layout. Test an off-main text path or a versioned asynchronous metric response. Do not re-enter the VM from paint or block either owner waiting for the other.
- Conformance should include one identical pack with typed fake services, same semantic state transitions and event order, varying fonts, scale, RTL and width changes. Match each renderer's measured text with its actual drawing. Compare keyboard focus, accessible actions, clipping and hit targets. Exercise delayed font loads, a failed staged listener, duplicate delivery, resize before presentation, old taps after reattachment and full recovery. Require one listener, no stale taps and zero leaked handles. A headless replay proves only protocol behavior.
- If GPUI cannot expose actual presentation, label observations as paint or draw only. Never promote a queue acknowledgement to a visible-frame measurement. For components requiring a host capability unavailable in the backend, fail required components at startup or select a declared fallback for optional ones. Use precise diagnostics rather than mismatched controls.

### Gaps
- No GPUI integration, native accessibility test or text-metric experiment was run. GPUI desktop is a proposed portability proof. Mobile availability cannot be inferred from it.
