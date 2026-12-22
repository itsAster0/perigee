#![forbid(unsafe_code)]
extern crate perigee_ffi as boltffi;
perigee_ffi::scaffolding!();

perigee_ffi::platform_http!();
perigee_ffi::platform_system!();
perigee_ffi::platform_picker!();
perigee_ffi::platform_device_key!();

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
}

perigee_ffi::platform_notifications!();

perigee_ffi::platform_background!();
