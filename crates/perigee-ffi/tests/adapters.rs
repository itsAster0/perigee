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

perigee_ffi::platform_notifications!();

perigee_ffi::platform_background!();
