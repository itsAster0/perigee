//! Unit tests for module descriptors, strongly-typed IDs, native requirements, host events and
//! fault redaction helpers.

#![forbid(unsafe_code)]

use perigee_types::error::{
    Diagnostic, Fault, FaultCode, ModuleFault, Phase, redact_text, safe_panic_message,
};
use perigee_types::schema::Platform;
use perigee_types::{
    ContextGen, GrantEpoch, HostEvent, LeaseId, MemoryPressure, ModuleLimits, ModuleOpSpec,
    ModuleSpec, NativeRequirement, NativeRequirementKind, OpId, OpMode, SessionGen, StreamId,
    StreamMode, TaskId, Value, ValueError, Version,
};

#[test]
fn strongly_typed_ids_have_ordering_equality_and_defaults() {
    assert_eq!(OpId::default(), OpId(0));
    assert_eq!(TaskId::default(), TaskId(0));
    assert_eq!(StreamId::default(), StreamId(0));
    assert_eq!(ContextGen::default(), ContextGen(0));
    assert_eq!(SessionGen::default(), SessionGen(0));
    assert_eq!(GrantEpoch::default(), GrantEpoch(0));
    assert_eq!(LeaseId::default(), LeaseId(0));

    assert!(OpId(1) < OpId(2));
    assert!(TaskId(10) < TaskId(20));
    assert!(StreamId(1) < StreamId(9));
    assert!(ContextGen(1) < ContextGen(2));
    assert!(SessionGen(3) < SessionGen(4));
    assert!(GrantEpoch(1) < GrantEpoch(2));
    assert!(LeaseId(5) < LeaseId(6));
    assert_ne!(MemoryPressure::Moderate, MemoryPressure::Critical);
}

#[test]
fn module_spec_lookup_platform_and_timeout_helpers() {
    let echo = ModuleOpSpec::new(1, "echo", OpMode::Sync)
        .doc("Returns the input payload unchanged")
        .grant("echo.read");
    let fetch = ModuleOpSpec::new(2, "fetch", OpMode::Async)
        .doc("Runs asynchronously")
        .timeout_ms(5_000);
    let watch = ModuleOpSpec::new(3, "watch", OpMode::Stream(StreamMode::State));
    let events = ModuleOpSpec::new(4, "events", OpMode::Stream(StreamMode::Ordered));

    let spec = ModuleSpec {
        name: "@acme/sample".into(),
        version: Version::new(1, 2),
        doc: "Sample module".to_owned(),
        platforms: vec![Platform::Android],
        grants: vec!["sample.access".to_owned(), "echo.read".to_owned()],
        ops: vec![echo.clone(), fetch.clone(), watch.clone(), events.clone()],
        limits: ModuleLimits::default(),
    };

    assert_eq!(spec.op(OpId(1)), Some(&echo));
    assert_eq!(spec.op(OpId(99)), None);
    assert_eq!(spec.op_named("fetch"), Some(&fetch));
    assert_eq!(spec.op_named("missing"), None);

    // Module-level and op-level grants are deduplicated in declaration order.
    let echo_grants: Vec<&str> = spec.required_grants(&echo).collect();
    assert_eq!(echo_grants, vec!["sample.access", "echo.read"]);
    let fetch_grants: Vec<&str> = spec.required_grants(&fetch).collect();
    assert_eq!(fetch_grants, vec!["sample.access", "echo.read"]);

    assert!(spec.supports_platform(Platform::Android));
    assert!(!spec.supports_platform(Platform::Ios));

    assert_eq!(
        spec.effective_timeout_ms(&echo),
        ModuleLimits::DEFAULT_TIMEOUT_MS
    );
    assert_eq!(spec.effective_timeout_ms(&fetch), 5_000);

    let portable = ModuleSpec {
        platforms: vec![],
        ..spec
    };
    assert!(portable.supports_platform(Platform::Android));
    assert!(portable.supports_platform(Platform::Ios));
}

#[test]
fn module_limits_validate_and_enforce_value_bounds() {
    let defaults = ModuleLimits::default();
    assert_eq!(defaults.validate(), Ok(()));

    assert!(
        ModuleLimits {
            max_arg_bytes: 0,
            ..defaults
        }
        .validate()
        .is_err()
    );
    assert!(
        ModuleLimits {
            max_result_bytes: 0,
            ..defaults
        }
        .validate()
        .is_err()
    );
    assert!(
        ModuleLimits {
            max_queue_items: 0,
            ..defaults
        }
        .validate()
        .is_err()
    );
    assert!(
        ModuleLimits {
            max_queue_bytes: 0,
            ..defaults
        }
        .validate()
        .is_err()
    );
    assert!(
        ModuleLimits {
            default_timeout_ms: 0,
            ..defaults
        }
        .validate()
        .is_err()
    );

    let tight = ModuleLimits {
        max_arg_bytes: 8,
        max_result_bytes: 16,
        ..defaults
    };
    assert_eq!(
        tight.arg_value_limits().check(&Value::from("12345678")),
        Ok(())
    );
    assert_eq!(
        tight.arg_value_limits().check(&Value::from("123456789")),
        Err(ValueError::TooLarge)
    );
    assert_eq!(
        tight.result_value_limits().check(&Value::Number(f64::NAN)),
        Err(ValueError::NotFinite)
    );
}

#[test]
fn native_requirement_display_and_ordering() {
    let perm = NativeRequirement::new(
        Platform::Android,
        NativeRequirementKind::Permission,
        "android.permission.POST_NOTIFICATIONS",
    );
    assert_eq!(
        perm.to_string(),
        "android permission android.permission.POST_NOTIFICATIONS"
    );

    let dep = NativeRequirement::new(
        Platform::Android,
        NativeRequirementKind::Dependency,
        "androidx.core:core-ktx",
    )
    .with_value("1.13.0");
    assert_eq!(
        dep.to_string(),
        "android dependency androidx.core:core-ktx=1.13.0"
    );
    assert_ne!(perm, dep);
}

#[test]
fn host_event_expiry_uses_monotonic_clock_deadline() {
    let immortal = HostEvent::new("lifecycle", Value::from("foreground"));
    assert!(!immortal.is_expired(0));
    assert!(!immortal.is_expired(u64::MAX));

    let timed = HostEvent::new("broadcast", Value::Bool(true)).expires_at(500);
    assert!(!timed.is_expired(499));
    assert!(timed.is_expired(500));
    assert!(timed.is_expired(501));
}

#[test]
fn module_fault_and_redaction_never_leak_private_data() {
    let secret = "bearer-secret-token-99421";
    let (fault, raw_diag) = Fault::new(
        FaultCode::Denied,
        Phase::Task,
        &format!("rejected {secret}"),
    );

    // Fault itself and safe_message carry only code, phase and opaque incident ID.
    let safe = fault.safe_message();
    assert!(!safe.contains(secret));
    assert!(safe.contains("denied"));
    assert!(safe.contains("task"));
    assert_eq!(fault.safe_summary(), "denied");

    // Redacting a diagnostic strips dynamic text while preserving incident linkage.
    let redacted = raw_diag.redact(fault.code, fault.phase);
    assert_eq!(redacted.incident, fault.incident);
    assert!(!redacted.message().contains(secret));
    assert_eq!(redacted.message(), redact_text(fault.code, fault.phase));

    // ModuleFault only accepts static metadata and converts cleanly to Fault + Diagnostic.
    let mf = ModuleFault::deadline("operation timed out");
    assert_eq!(mf.to_string(), "deadline: operation timed out");
    let (mfault, mdiag) = mf.into_fault(Phase::Task);
    assert_eq!(mfault.code, FaultCode::Deadline);
    assert_eq!(mfault.phase, Phase::Task);
    assert_eq!(mdiag.incident, mfault.incident);
    assert_eq!(mdiag.message(), "operation timed out");

    // Static diagnostics and safe panic strings contain no dynamic data.
    let static_diag = Diagnostic::from_static(7, "queue full");
    assert_eq!(static_diag.incident, 7);
    assert_eq!(static_diag.message(), "queue full");
    assert_eq!(
        safe_panic_message(Phase::Subscription),
        "panic in subscription"
    );
}
