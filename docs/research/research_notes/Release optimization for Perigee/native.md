# Native release optimization for Perigee

## What can ship by default on Android and Apple?

### Takeaway
Use the Android Kotlin Toolchain release variant with documented R8 and resource shrinking, a minimal explicit bridge and independently verifiable symbol files. On Apple, optimize the linked app and inspect device variants. Hold platform-specific profiling changes for experiments.

### Cited Findings
- Kotlin Toolchain 0.13 explicitly documents automatic release minification, resource shrinking, optimized ProGuard defaults, module-level `proguard-rules.pro` discovery and AAB packaging with `kotlin package -m <module>`. This confirms the workflow without maintaining Gradle project files. Pin the version and recheck on upgrade. [Kotlin Toolchain 0.13 Android app](https://kotlin-toolchain.org/0.13/user-guide/product-types/android-app/#code-shrinking)
- Android differentiates downcalls, generally protected by default native-method rules, from upcalls invisible to R8. Upcalls may need class and member names, descriptors, constructors and fields kept precisely. R8 operates on managed code. [JNI keep rules](https://developer.android.com/topic/performance/app-optimization/jni-keep-rules)
- The NDK recommends controlling exports. Only exporting JNI_OnLoad fits dynamic registration. Name-based linkage needs the individual JNI exports. [NDK visibility](https://developer.android.com/ndk/guides/symbol-visibility)
- Baseline profile inclusion can be verified in the AAB at `BUNDLE-METADATA/com.android.tools.build.profiles/baseline.prof` or APK at `assets/dexopt/baseline.prof`. Profile generation is possible on an emulator but timing evidence there is limited. [Profile verification](https://developer.android.com/topic/performance/baselineprofiles/debug-baseline-profiles)
- Apple documents DEAD_CODE_STRIPPING mapping to linker dead stripping, link maps and DWARF with dSYM. UUIDs must match for symbolication. [Xcode build settings](https://developer.apple.com/documentation/xcode/build-settings-reference) and [UUID match](https://developer.apple.com/documentation/xcode/locating-a-missing-debug-symbol-file)
- Android supports archiving unstripped native libraries outside the shipping artifact for other build systems. R8 mapping supports recovery of original stack frames. [Native symbols](https://developer.android.com/build/include-native-symbols) and [retrace](https://developer.android.com/tools/retrace)

### Inferences
- Generate a manifest of just the chosen host, renderer and control providers plus transitive native dependencies. Feed that same selection into bindings, resources, platform registration and keep-rule generation. Avoid hidden discovery, blanket keep rules and a permanent registry rooting every plugin. If compatible packs can select controls dynamically, retain their declared capability union. Never infer absence from one script run.
- Perigee Task 3 should inspect the concrete BoltFFI downcalls, dynamic lookup, callbacks and exports first. Produce a narrow tested allowlist. Do not assume a custom linker script is supported alongside Rust/BoltFFI export control. Verify final ELF dynamic exports and platform release callback paths before reducing visibility. A symbol removed from a table alone cannot demonstrate that the machine code disappeared.
- Preserve Android mapping, build IDs, native symbol files, Apple archives and dSYMs privately. Ensure debug information exists before splitting or stripping. Keep a synthetic managed and native fault whose release stack must resolve to the correct function. Inspect link maps for registration roots and accidentally retained Apple frameworks. Keep required lifecycle hooks and callback paths tested. Build an arm64 Apple archive separately from simulator correctness tests.

### Gaps
- The selected toolchain for Perigee is not pinned yet. Release automation and resource shrinking are documented in 0.13. App-specific Baseline Profile generation and merging through this exact CLI remain unproven. Test presence, coverage of actual entry points and installation before analyzing startup. No Perigee artifacts exist or were built.

## Which checks establish low incremental cost?

### Takeaway
Prove exclusion using counterfactual builds and package inspection, then assess cost in compatible distribution units. Measure overhead even when a selected capability stays idle.

### Cited Findings
- Android `bundletool get-size total` estimates compressed download size from an APK set, with device dimensions and spec filters. [bundletool](https://developer.android.com/tools/bundletool)
- Apple's App Thinning Size Report includes compressed and uncompressed per-variant size estimates. [App size guidance](https://developer.apple.com/documentation/xcode/reducing-your-app-s-size?changes=_6)
- Android documents the R8 diagnostic `-whyareyoukeeping` to trace unexpected retention. [Troubleshooting R8](https://developer.android.com/topic/performance/app-optimization/test-and-troubleshoot-the-optimization)
- Current [Perigee Cards plan](../../../superpowers/plans/2026-12-18-m1-cards.md) sets a provisional +3 MiB estimated arm64 download review threshold against Compose and Tasks 3/16 exercise release behavior and benchmarking.

### Inferences
- Independently build A, minimal host with optional package unavailable, B, package available in the checkout but disabled, C, selected and idle, D, selected and exercised. Compare B−A for accidental cost and C−B for enabled cost. D should use C's binary. Verify the check catches a deliberately retained fixture. Keep native Compose reference, empty engine, Cards and optional package comparisons distinct. Compare signed artifacts normalized for metadata differences. Disable a large plugin again to detect stale packaging.
- Hold toolchains, fonts, language coverage, OS, density, ABI, optimization and pack content fixed. Build AAB then APK sets using an identical checked-in arm64 device specification and compare `bundletool get-size total --apks=app.apks --device-spec=arm64.json`. Record estimated download and installed footprint separately. Attribute by DEX, native sections, resources, assets and pack. Use Apple's thinned variants rather than unthinned XCFramework or simulator sizes. No universal APK vs split comparisons. Avoid dropping languages for a headline number.
- Fail deterministic exclusion checks for absent optional code, native exports, manifest permissions, receivers, framework dependencies, pack assets, keep-rule roots, inspector, development servers and startup initialization. Verify selected components survive actual minification, including both bridge initialization orders, callbacks after attachment replacement, exception conversion and the next valid callback. Preserve validation, recovery and redaction in ship builds. A profile build with probes is diagnostic only. Repeat final observations without probes.
- Record distributions of startup, peak memory, idle wakes and threads per enabled capability. Only gate dynamic measurements after a noise baseline. An emulator or simulator cannot settle device energy and frame behavior.

### Gaps
- No platform speed or size claim is justified until linked builds exist. Only toolchain documentation and local project constraints were inspected. No device or release action performed.
