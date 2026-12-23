#![forbid(unsafe_code)]
extern crate perigee_ffi as boltffi;
perigee_ffi::scaffolding!();

perigee_ffi::platform_http!();
perigee_ffi::platform_system!();
perigee_ffi::platform_picker!();
perigee_ffi::platform_device_key!();
perigee_ffi::platform_websocket!();

#[test]
fn rejects_malformed_keys() {
    use perigee_plugin_storage::DeviceKeyProvider;
    struct BadKey;
    impl platform_device_key::PlatformDeviceKey for BadKey {
        fn load_or_create(&self) -> Result<Vec<u8>, perigee_ffi::PerigeeHostError> {
            Ok(vec![0; 31])
        }
    }
    assert!(
        platform_device_key::HostDeviceKey(std::sync::Arc::new(BadKey))
            .load_or_create()
            .is_err()
    );
}

#[test]
fn picker_enforces_size_and_cancellation() {
    use perigee_plugin_documents::{DocumentPicker, DocumentPickerError, PickRequest};
    use platform_picker::{HostPicker, PlatformPicker, SelectedFile};
    use std::sync::{Arc, atomic::AtomicBool};

    struct Picker;
    impl PlatformPicker for Picker {
        fn select_file(
            &self,
            _: Vec<String>,
            limit: i32,
        ) -> Result<Option<SelectedFile>, perigee_ffi::PerigeeHostError> {
            assert_eq!(limit, 1);
            Ok(Some(SelectedFile {
                name: "x".into(),
                mime_type: "text/plain".into(),
                bytes: vec![1, 2],
            }))
        }
    }
    let picker = HostPicker(Arc::new(Picker));
    let request = PickRequest {
        mime_types: vec![],
        max_bytes: 1,
    };
    assert!(matches!(
        picker.pick(&request, &AtomicBool::new(false)),
        Err(DocumentPickerError::TooLarge(_))
    ));
    assert_eq!(picker.pick(&request, &AtomicBool::new(true)), Ok(None));
}

#[test]
fn a_clipboard_read_reaches_the_host_unless_it_was_cancelled() {
    use perigee_ffi::PerigeeHostError;
    use perigee_plugin_system::{SystemActionError, SystemActions};
    use perigee_sdk::CancelFlag;
    use platform_system::{
        HostSystemActions, PlatformCredential, PlatformFile, PlatformSystemActions,
    };
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Default)]
    struct Host(AtomicUsize);
    #[rustfmt::skip]
    impl PlatformSystemActions for Host {
        fn read_text(&self) -> Result<Option<String>, PerigeeHostError> {
            let earlier = self.0.fetch_add(1, Ordering::Relaxed);
            Ok((earlier == 0).then(|| "48213".to_owned()))
        }
        fn open_file(&self, _: PlatformFile) -> Result<bool, PerigeeHostError> { unreachable!() }
        fn print_file(&self, _: PlatformFile) -> Result<bool, PerigeeHostError> { unreachable!() }
        fn share(&self, _: Vec<PlatformFile>, _: Option<String>, _: Option<String>) -> Result<bool, PerigeeHostError> { unreachable!() }
        fn open_url(&self, _: String, _: bool) -> Result<bool, PerigeeHostError> { unreachable!() }
        fn open_app_settings(&self, page: String) -> Result<bool, PerigeeHostError> {
            Ok(page == "notifications")
        }
        fn export_file(&self, _: PlatformFile) -> Result<bool, PerigeeHostError> { unreachable!() }
        fn haptic(&self, _: String) -> Result<bool, PerigeeHostError> { unreachable!() }
        fn confirm_device_owner(&self, _: String) -> Result<bool, PerigeeHostError> { unreachable!() }
        fn confirm_device_owner_status(&self, _: String) -> Result<String, PerigeeHostError> { unreachable!() }
        fn copy_text(&self, _: String, _: Option<String>, _: bool) -> Result<bool, PerigeeHostError> { unreachable!() }
        fn save_credentials(&self, _: String, _: String) -> Result<bool, PerigeeHostError> { unreachable!() }
        fn pick_credentials(&self, _: Option<String>) -> Result<Option<PlatformCredential>, PerigeeHostError> { unreachable!() }
    }

    let host = Arc::new(Host::default());
    let actions = HostSystemActions(host.clone());
    let cancelled = CancelFlag::new();
    cancelled.cancel();
    assert_eq!(
        actions.read_text(&cancelled),
        Err(SystemActionError::Cancelled)
    );
    assert_eq!(host.0.load(Ordering::Relaxed), 0, "nothing was read");
    let live = CancelFlag::new();
    assert_eq!(actions.read_text(&live), Ok(Some("48213".to_owned())));
    assert_eq!(actions.read_text(&live), Ok(None), "and nothing was kept");
    assert_eq!(
        actions.open_app_settings(perigee_plugin_system::AppSettingsPage::Notifications, &live),
        Ok(true)
    );
    assert_eq!(
        actions.open_app_settings(perigee_plugin_system::AppSettingsPage::Details, &cancelled),
        Err(SystemActionError::Cancelled)
    );
}

perigee_ffi::platform_notifications!();

#[test]
fn frames_cross_with_their_end_or_as_unsupported() {
    use perigee_ffi::PerigeeHostError;
    use perigee_plugin_notifications::{
        FrameSet, Notifications,
        modules::{ModuleValue, notifications::ScheduleFramesArgs},
    };
    use perigee_types::{Value, error::FaultCode};
    use platform_notifications::{
        HostNotifications, LocalNotification, NotificationFrame, NotificationPress,
        PlatformNotifications, PromotedNotifications,
    };
    use std::sync::Arc;

    struct Host;
    #[rustfmt::skip]
    impl PlatformNotifications for Host {
        fn schedule_frames(&self, group: String, frames: Vec<NotificationFrame>, redraw_every_ms: i64) -> Result<bool, PerigeeHostError> {
            assert_eq!((group.as_str(), redraw_every_ms), ("day", 0));
            let seen: Vec<_> = frames.iter().map(|f| (f.notice.id.as_str(), f.from_ms, f.end_ms)).collect();
            assert_eq!(seen, [("a", 10, 20), ("b", 10, 15)]);
            assert!(frames.iter().all(|f| f.notice.title == "🧪 Lab" && f.notice.auto_cancel && f.notice.at_ms == 0));
            for frame in &frames {
                // The emoji takes four bytes and two UTF-16 units.
                let title = frame.notice.title_tone.as_ref().unwrap();
                assert_eq!((title.start, title.end, title.tone.as_str()), (3, 6, "danger"));
                assert_eq!(frame.notice.body_tone, None);
                let bar = frame.notice.progress.as_ref().unwrap();
                assert_eq!(bar.segment_tones, ["", "safe"]);
                assert_eq!(bar.point_tones, ["info"]);
            }
            Ok(true)
        }
        fn clear_frames(&self, _: String) -> Result<bool, PerigeeHostError> { Err(PerigeeHostError::Unsupported) }
        fn permission(&self, _: bool) -> Result<String, PerigeeHostError> { Err(PerigeeHostError::Unavailable) }
        fn channel(&self, _: String, _: String, _: Option<String>, _: bool) -> Result<bool, PerigeeHostError> { unreachable!() }
        fn post(&self, _: LocalNotification) -> Result<bool, PerigeeHostError> { unreachable!() }
        fn cancel(&self, _: String) -> Result<bool, PerigeeHostError> { unreachable!() }
        fn drain_events(&self) -> Result<Vec<NotificationPress>, PerigeeHostError> { unreachable!() }
        fn watch_events(&self) -> Result<(), PerigeeHostError> { unreachable!() }
        fn watch_opened(&self) -> Result<(), PerigeeHostError> { unreachable!() }
        fn promoted_status(&self) -> Result<PromotedNotifications, PerigeeHostError> { unreachable!() }
    }

    let record = |fields: Vec<(&str, Value)>| {
        Value::Record(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
    };
    let text = |s: &str| Value::Str(s.to_owned());
    let frame = |id: &str, expires: Option<f64>| {
        let mut fields = vec![
            ("id", text(id)),
            ("from_ms", Value::Number(10.0)),
            ("to_ms", Value::Number(20.0)),
            (
                "content",
                record(vec![
                    ("channel", text("news")),
                    ("title", text("🧪 Lab")),
                    (
                        "title_tone",
                        record(vec![
                            ("from", Value::Number(6.0)),
                            ("to", Value::Number(8.0)),
                            ("tone", text("danger")),
                        ]),
                    ),
                    ("body", text("")),
                    (
                        "progress",
                        record(vec![
                            ("value", Value::Number(1.0)),
                            ("max", Value::Number(9.0)),
                            (
                                "segments",
                                Value::List(vec![Value::Number(4.0), Value::Number(5.0)]),
                            ),
                            (
                                "segment_tones",
                                Value::List(vec![text("none"), text("safe")]),
                            ),
                            ("points", Value::List(vec![Value::Number(4.0)])),
                            ("point_tones", Value::List(vec![text("info")])),
                        ]),
                    ),
                ]),
            ),
        ];
        fields.extend(expires.map(|ms| ("expires_ms", Value::Number(ms))));
        record(fields)
    };
    let args = record(vec![
        ("group", text("day")),
        (
            "frames",
            Value::List(vec![frame("a", None), frame("b", Some(15.0))]),
        ),
    ]);
    let set = FrameSet::try_from(ScheduleFramesArgs::from_module_value(args).unwrap()).unwrap();
    let host = HostNotifications(Arc::new(Host));
    assert_eq!(host.schedule_frames(set), Ok(true));
    let code = |fault: perigee_types::ModuleFault| fault.code;
    assert_eq!(
        host.clear_frames("day".into()).map_err(code),
        Err(FaultCode::Unsupported)
    );
    assert_eq!(
        host.permission(false).map_err(code),
        Err(FaultCode::Unavailable)
    );
}

perigee_ffi::platform_push!();

#[test]
fn push_messages_cross_and_a_failure_is_unavailable() {
    use perigee_ffi::PerigeeHostError;
    use perigee_plugin_notifications::{Push, PushService};
    use platform_push::{
        HostPush, PlatformPush, PlatformPushMessage, push_message_stored, push_token_changed,
    };

    struct Host {
        token: Result<Option<String>, PerigeeHostError>,
    }
    impl PlatformPush for Host {
        fn token(&self) -> Result<Option<String>, PerigeeHostError> {
            self.token.clone()
        }
        fn watch_token(&self) -> Result<(), PerigeeHostError> {
            Err(PerigeeHostError::Unavailable)
        }
        fn drain_messages(&self) -> Result<Vec<PlatformPushMessage>, PerigeeHostError> {
            Ok(vec![PlatformPushMessage {
                id: "1".into(),
                title: Some("Hi".into()),
                body: None,
                keys: vec!["b".into(), "a".into()],
                values: vec!["2".into(), "1".into()],
                at_ms: 5,
            }])
        }
        fn watch_messages(&self) -> Result<(), PerigeeHostError> {
            Ok(())
        }
    }
    let host = |token| HostPush(std::sync::Arc::new(Host { token }));
    let push = host(Ok(Some("abc".into())));
    let token = push.token().unwrap().unwrap();
    assert_eq!(
        (token.token.as_str(), token.service),
        ("abc", PushService::Apns)
    );
    assert_eq!(host(Ok(None)).token(), Ok(None));
    let failed = host(Err(PerigeeHostError::Unavailable));
    assert_eq!(failed.token().unwrap_err().code.name(), "unavailable");
    assert_eq!(push.watch_token().unwrap_err().code.name(), "unavailable");

    let [message] = &push.drain_messages().unwrap()[..] else {
        panic!("one message");
    };
    assert_eq!(
        (message.title.as_deref(), message.body.as_deref()),
        (Some("Hi"), None)
    );
    assert_eq!(
        (message.data["a"].as_str(), message.data["b"].as_str()),
        ("1", "2")
    );
    // Nobody listens, so the host has to start a job.
    push_token_changed("abc".into());
    assert!(!push_message_stored(1));
}

perigee_ffi::platform_background!();

#[test]
fn a_failed_job_tells_the_host_why() {
    use perigee_builtins::{BundledAssets, Components};
    use perigee_core::{Admission, EngineBuilder, EngineConfig, GrantPolicy, GrantSet, Limits};
    use perigee_ffi::PerigeeHostError;
    use perigee_types::{
        Version, VersionRange,
        error::{FaultCode, Phase},
        pack::{PackKind, PackManifest, Program},
    };
    use perigee_vm::{Host, VmFault};
    use platform_background::{PlatformJobControl, ScheduledJob, run};

    struct Running;
    impl PlatformJobControl for Running {
        fn stopped(&self) -> Result<bool, PerigeeHostError> {
            Ok(false)
        }
    }
    struct Refused;
    impl perigee_test::Script for Refused {
        fn mount(&mut self, _: &Program, _: &mut dyn Host) -> Result<(), VmFault> {
            let why = "can't import `@perigee/files`: missing grant `files.use`";
            Err(VmFault::new(FaultCode::Denied, Phase::Setup, why))
        }
    }
    let manifest = PackManifest {
        id: "@test/jobs".into(),
        version: Version::new(1, 0),
        kind: PackKind::Code,
        entry: Some("main.luau".into()),
        api: "0.1..1.0".parse().unwrap(),
        sdk: VersionRange::compatible(perigee_sdk::SDK_VERSION),
        std: "0.1..1.0".parse().unwrap(),
        components: Default::default(),
        platform_components: Default::default(),
        optional_components: Default::default(),
        modules: Default::default(),
        optional: Default::default(),
        grants: vec![],
        codegen: Default::default(),
        files: vec![],
    };
    let files = vec![("main.luau".into(), b"return nil".to_vec())];
    let pack = perigee_pack::bundle(
        "@test/jobs",
        vec![perigee_pack::PackSource { manifest, files }],
    );
    let hash = perigee_pack::hash(&pack.manifest).to_string();
    let builder = EngineBuilder::new(EngineConfig {
        admission: Admission::new(Limits::default()).unwrap(),
        platform: perigee_ffi::platform(),
        renderer: None,
        debug: false,
    })
    .grant_policy(GrantPolicy::deny_all())
    .vm_factory(perigee_test::FakeFactory::new(|_| {
        Ok(Box::new(Refused) as _)
    }))
    .plugin(Components)
    .plugin(BundledAssets::new(pack.encode()))
    .provider(BundledAssets::PROVIDER);
    let job = ScheduledJob {
        id: "news".into(),
        handler: "refresh".into(),
        input: String::new(),
        network: false,
        interval_ms: 0,
        delay_ms: 0,
    };
    let outcome = run(builder, job, &hash, GrantSet::new(), 20_000, &Running);
    assert_eq!((&*outcome.result, &*outcome.error), ("failure", "denied"));
    assert_eq!(
        outcome.detail,
        "can't import `@perigee/files`: missing grant `files.use`"
    );
}

perigee_ffi::platform_dnd!();

#[test]
fn a_dnd_schedule_reaches_the_host_and_a_failure_is_unavailable() {
    use perigee_ffi::PerigeeHostError;
    use perigee_plugin_dnd::{
        DndActions,
        modules::dnd::{SetRuleArgs, SetRuleArgsWindows},
    };
    use perigee_types::ModuleFault;
    use platform_dnd::{HostDnd, PlatformDnd, PlatformDndStatus, PlatformDndWindow};

    struct Host;
    #[rustfmt::skip]
    impl PlatformDnd for Host {
        fn status(&self) -> Result<PlatformDndStatus, PerigeeHostError> {
            Ok(PlatformDndStatus { supported: true, granted: false })
        }
        fn open_access_settings(&self) -> Result<bool, PerigeeHostError> { Ok(true) }
        fn set_rule(&self, name: String, trigger: String, windows: Vec<PlatformDndWindow>) -> Result<bool, PerigeeHostError> {
            assert_eq!((&*name, &*trigger), ("Classes", "In class"));
            let [only] = &windows[..] else { panic!("one window") };
            assert_eq!((only.from_ms, only.to_ms, &*only.label), (1_800_000_000_000, 1_800_000_000_001, "Maths"));
            Ok(true)
        }
        fn remove_rule(&self) -> Result<bool, PerigeeHostError> { Err(PerigeeHostError::Unavailable) }
    }
    let host = HostDnd(std::sync::Arc::new(Host));
    let status = host.status().unwrap();
    assert!(status.supported && !status.granted);
    assert_eq!(host.open_access_settings(), Ok(true));
    let args = SetRuleArgs {
        name: "Classes".into(),
        trigger_description: "In class".into(),
        windows: vec![SetRuleArgsWindows {
            from_ms: 1_800_000_000_000.0,
            to_ms: 1_800_000_000_001.0,
            label: "Maths".into(),
        }],
    };
    assert_eq!(host.set_rule(args), Ok(true));
    let fault = ModuleFault::unavailable("Do Not Disturb unavailable");
    assert_eq!(host.remove_rule(), Err(fault));
}

perigee_ffi::platform_calendar!();

#[test]
fn a_calendar_sync_reaches_the_host_and_a_failure_is_unavailable() {
    use perigee_ffi::PerigeeHostError;
    use perigee_plugin_calendar::{
        CalendarActions,
        modules::calendar::{RequestResult, StatusResult, SyncArgs, SyncArgsEvents, SyncResult},
    };
    use perigee_types::{ModuleFault, error::FaultCode};
    use platform_calendar::{
        HostCalendar, PlatformCalendar, PlatformCalendarChanges, PlatformCalendarEvent,
    };

    struct Host(&'static str);
    #[rustfmt::skip]
    impl PlatformCalendar for Host {
        fn status(&self) -> Result<String, PerigeeHostError> { Ok(self.0.into()) }
        fn request(&self) -> Result<String, PerigeeHostError> { Ok(self.0.into()) }
        fn sync(&self, name: String, color: Option<String>, zone: String, from_ms: i64, events: Vec<PlatformCalendarEvent>) -> Result<PlatformCalendarChanges, PerigeeHostError> {
            assert_eq!((&*name, color.as_deref(), &*zone, from_ms), ("Classes", Some("#1A73E8"), "Asia/Kolkata", 1_800_000_000_000));
            let [only] = &events[..] else { panic!("one event") };
            assert_eq!((&*only.key, &*only.title, only.all_day), ("maths", "Maths", false));
            assert_eq!((only.start_ms, only.end_ms), (1_800_000_000_000, 1_800_000_000_001));
            assert_eq!((only.location.as_deref(), only.description.as_deref()), (Some("Room 4"), None));
            Ok(PlatformCalendarChanges { inserted: 1, updated: 2, deleted: 3, unchanged: 4 })
        }
        fn remove(&self) -> Result<bool, PerigeeHostError> { Err(PerigeeHostError::Unavailable) }
    }
    let host = |status| HostCalendar(std::sync::Arc::new(Host(status)));
    for (name, status) in [
        ("granted", StatusResult::Granted),
        ("denied", StatusResult::Denied),
        ("undetermined", StatusResult::Undetermined),
        ("unsupported", StatusResult::Unsupported),
    ] {
        assert_eq!(host(name).status(), Ok(status));
    }
    assert_eq!(host("granted").request(), Ok(RequestResult::Granted));
    assert_eq!(host("denied").request(), Ok(RequestResult::Denied));
    let unknown = host("later");
    assert_eq!(unknown.status().unwrap_err().code, FaultCode::Internal);
    assert_eq!(unknown.request().unwrap_err().code, FaultCode::Internal);

    let args = SyncArgs {
        name: "Classes".into(),
        color: Some("#1A73E8".into()),
        time_zone: "Asia/Kolkata".into(),
        from_ms: 1_800_000_000_000.0,
        events: vec![SyncArgsEvents {
            key: "maths".into(),
            title: "Maths".into(),
            start_ms: 1_800_000_000_000.0,
            end_ms: 1_800_000_000_001.0,
            all_day: None,
            location: Some("Room 4".into()),
            description: None,
        }],
    };
    let counts = SyncResult {
        inserted: 1.0,
        updated: 2.0,
        deleted: 3.0,
        unchanged: 4.0,
    };
    assert_eq!(host("granted").sync(args), Ok(counts));
    let fault = ModuleFault::unavailable("calendar unavailable");
    assert_eq!(host("granted").remove(), Err(fault));
}

perigee_ffi::platform_logs!();

#[test]
fn a_host_line_names_the_call_it_was_written_in() {
    use perigee_plugin_logs::{LevelFilter, LogBook};
    use perigee_sdk::enter_call;
    use perigee_types::CallId;
    use platform_logs::{HostLogLevel, connect, host_log};

    let write = |target: &str| host_log(HostLogLevel::Info, target.into(), "token=abc".into());
    write("Login");
    let book = LogBook::builder(std::sync::Arc::new(perigee_test::ManualClock::new()))
        .allow("Login", LevelFilter::INFO)
        .build();
    connect(book.clone());
    write("Other");
    host_log(HostLogLevel::Debug, "Login".into(), "too detailed".into());
    {
        let _scope = enter_call(Some(CallId(9)));
        write("Login");
    }
    let lines = book.read(0, None, 10).lines;
    assert_eq!(lines.len(), 1);
    assert_eq!(
        (lines[0].call, &*lines[0].message),
        (Some(9), "token=[hidden]")
    );
}

perigee_ffi::platform_insights!();

#[test]
fn the_host_adds_its_frames_and_saves_them() {
    use perigee_plugin_insights::Insights;
    use platform_insights::{connect, insights_detailed, record_frames, save_insights};

    record_frames(vec![1], 0);
    save_insights();
    assert!(!insights_detailed());
    let folder = std::env::temp_dir().join(format!("perigee-frames-{}", std::process::id()));
    let clock = std::sync::Arc::new(perigee_test::ManualClock::new());
    let insights = Insights::builder(clock, &folder, true).open();
    connect(insights.clone());
    assert!(insights_detailed());
    record_frames(vec![8_000, 700_000, -1], 41);
    save_insights();
    let frames = insights.report().frames;
    assert_eq!(
        (frames.time.count, frames.missed, frames.frozen),
        (3, 41, 1)
    );
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_socket_passes_bytes_and_errors_on() {
    use perigee_plugin_websocket::{PlatformTransport, SocketTarget, SocketTransport, StreamError};
    use platform_websocket::{HostSockets, PlatformSocketBytes, PlatformSockets};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Host(Mutex<Vec<String>>);
    impl Host {
        fn note(&self, line: String) {
            self.0.lock().unwrap().push(line);
        }
    }
    impl PlatformSockets for Host {
        fn prepare(
            &self,
            _: i64,
            host: String,
            port: i32,
            tls: bool,
            write_timeout_ms: i32,
        ) -> Result<(), perigee_ffi::PerigeeHostError> {
            self.note(format!("{host} {port} {tls} {write_timeout_ms}"));
            Ok(())
        }
        fn connect(&self, _: i64) -> Result<String, perigee_ffi::PerigeeHostError> {
            Ok(String::new())
        }
        fn read(&self, _: i64) -> Result<PlatformSocketBytes, perigee_ffi::PerigeeHostError> {
            Ok(PlatformSocketBytes {
                bytes: vec![1],
                error_kind: String::new(),
            })
        }
        fn write(&self, _: i64, bytes: Vec<u8>) -> Result<String, perigee_ffi::PerigeeHostError> {
            Ok(if bytes.is_empty() {
                "network"
            } else {
                "timeout"
            }
            .into())
        }
        fn close(&self, _: i64) -> Result<(), perigee_ffi::PerigeeHostError> {
            self.note("close".into());
            Ok(())
        }
    }
    let host = Arc::new(Host::default());
    let transport = PlatformTransport::new(Arc::new(HostSockets(host.clone())));
    let target = SocketTarget {
        host: "example.org".into(),
        port: 443,
        tls: true,
        write_timeout_ms: u64::MAX,
    };
    let stream = transport.stream(&target).unwrap();
    assert_eq!(stream.open(), Ok(()));
    assert_eq!(stream.read(), Ok(vec![1]));
    assert_eq!(stream.write(&[1]), Err(StreamError::Timeout));
    assert_eq!(stream.write(&[]), Err(StreamError::Network));
    drop(stream);
    let expected = ["example.org 443 true 2147483647", "close"];
    assert_eq!(*host.0.lock().unwrap(), expected);
}
