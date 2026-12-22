# Native host adapters

Select callbacks in the app bridge alongside its existing scaffolding. Each
macro needs only its matching plugin. System actions also use `perigee-sdk`.

```rust
extern crate perigee_ffi as boltffi;
perigee_ffi::scaffolding!();
perigee_ffi::platform_http!();
perigee_ffi::platform_device_key!();
perigee_ffi::platform_system!();
perigee_ffi::platform_picker!();
```

Pass the generated callbacks into the app's engine factory as
`Arc<dyn platform_http::PlatformHttpClient>`,
`Arc<dyn platform_device_key::PlatformDeviceKey>`,
`Arc<dyn platform_system::PlatformSystemActions>` and
`Arc<dyn platform_picker::PlatformPicker>`. Use only the selected arguments.
For example, with the plugin types and `std::sync::Arc` imported:

```rust
let transport = PlatformHttpTransport::new(Arc::new(platform_http::HostHttpClient(client)));
let http = HttpPlugin::builder(Arc::new(transport))
    .allow_host("api.example.org")
    .file_store(files.clone())
    .build();

let cipher = DeviceKeyCipher::new(&platform_device_key::HostDeviceKey(key))?;
let storage = StoragePlugin::builder()
    .secure_file_store("secure", path, Arc::new(cipher))?
    .build();

let system = SystemPlugin::builder(Arc::new(platform_system::HostSystemActions(actions.clone())))
    .file_store(files.clone())
    .build();
let documents = DocumentsPlugin::builder(Arc::new(platform_picker::HostPicker(picker)))
    .file_exporter(Arc::new(platform_system::PlatformExporter(actions)))
    .file_store(files)
    .build();
```

Include the matching source files from `android/perigee-boltffi/optional`
or `ios/BoltFFI/Optional` in the app adapter target alongside generated
bindings. They use the standard Kotlin package and Swift module names.
Create `HostHttpClient()` and pass it to the factory. Construct `HostPicker`
and `HostSystemActions` with the existing Android View helpers or the UIKit
presenter. Forward Android activity results to the document picker. Configure
a file provider for disk-backed exports. Keep platform permissions and grants
in the app.

## HTTP

Calls run on workers. The transport follows same-origin redirects, checks
policy on every redirect and updates the session jar at each URL. Explicit
Cookie headers override jar injection. Keep the process-wide Android
CookieHandler unset. Use `with_extra_ca_pems` only for app-selected trust
anchors. They apply to every host on that transport. The timeout applies
per hop. Closing a request releases its native stream even after cancellation.

## Device keys

Wrap `AndroidDeviceKeyProvider(context.noBackupFilesDir, alias)` or
`PerigeeKeychainKeyProvider(service: service, account: account)` in
`HostDeviceKey`. Use one alias or service and account per store and generation.
Keep the store out of backups. Android wraps the master with a Keystore AES
key. Keychain access requires an unlocked device. The master crosses into
Rust when opening the store. Propagate failures and keep the store closed.

The PGD1 envelope uses a fresh 24-byte OS nonce, a keyed BLAKE3 output stream
and an independent keyed BLAKE3 tag over the length-prefixed storage key,
version, nonce and ciphertext. This custom format has no external security
review. It does not detect deletion or rollback. To rotate, migrate to a
new store under a new alias, publish it atomically and retire the old key
only after verification.
