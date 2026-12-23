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

## Compiled scripts

Luau compiles before it runs. Perigee does that in the background as soon as the engine starts and
`loadBundle()` accepts the bundle, so an app needs nothing for it. To keep the result between
launches, give the engine a folder:

```rust
.vm_factory(LuauFactory::new().cache_dir(host_config.cache_dir.clone()))
```

```kotlin
hostConfig = HostConfig(cacheDir = cacheDir.absolutePath)
```

New apps from `perigee new` do this already. The first launch after an update compiles and writes
two files in `perigee-code`, one for Perigee and one for the app's bundle. Later launches read them.
The system may delete them at any time.

- **The folder must be private to the app**, such as Android's `cacheDir` or iOS's `Caches`. Luau
  runs compiled code without checking it, so whoever can write there controls the app. A checksum
  finds damage, not an attack.
- A file only counts for the same bundle, the same scripts and the same Luau build. Otherwise it is
  written again.
- Call `loadBundle()` as early as possible. All time between it and the first mount goes to
  compiling. It also reads the file, so keep it on a worker thread.
- Files that load only when a screen opens are compiled ahead too.

## HTTP

Calls run on workers. The transport follows same-origin redirects, checks
policy on every redirect and updates the session jar at each URL. Explicit
Cookie headers override jar injection. Keep the process-wide Android
CookieHandler unset. Use `with_extra_ca_pems` only for app-selected trust
anchors. They apply to every host on that transport. The timeout applies
per hop. Closing a request releases its native stream even after cancellation.

Every session uses the system proxy, including one set for the current Wi-Fi network. To let a
debugging proxy read https, a session must also trust the CA that the user installed for it:

```lua
local can = http.features() -- { inspect: boolean, http_engine: boolean }
local session = http.create_session({ inspect = can.inspect and debug_proxy() })
```

- `inspect` is off by default and needs `HttpPlugin::builder(..).allow_inspection(true)`. Without
  it the call raises `denied`. Whoever can install a CA on the phone can then read the session, so
  offer it as a developer setting. Other sessions keep refusing the proxy's certificate.
- iOS already trusts the roots that the user enabled in Settings, so `inspect` changes nothing there.

`engine = "http_engine"` sends a session's requests over Android's `HttpEngine`, with HTTP/3 where
the server offers it. The default is `"platform"`. It needs Android 14. Elsewhere the call raises
`unsupported`, so show the choice only if `features().http_engine` is true. To include it:

1. Add the `perigee-http` module and declare `android.permission.ACCESS_NETWORK_STATE`.
2. Create `HostHttpClient(HttpEngineClient.create(context))`. `create` returns null before Android 14.

`HttpEngine` takes its trusted CAs only from the app's network security config. It ignores
`with_extra_ca_pems`, and together with `inspect` the call raises `invalid_argument`. With
`follow_redirects = false`, a redirect arrives without its body.

## Web images

`ui.Image` loads `https://` sources once the app says from which hosts. It needs
no plugin. Without this, such an image only shows its placeholder.

```kotlin
// In Application.onCreate.
PerigeeImageSources.remote = RemoteImages(
    hosts = listOf("img.example.org", "*.cdn.example.org"),
    folder = File(cacheDir, "perigee-images"),
)
```

```swift
// Before the first surface.
PerigeeImageSources.remote = RemoteImages(hosts: ["img.example.org", "*.cdn.example.org"])
```

```lua
ui.Image({ source = user.photo_url, placeholder = "avatar", fit = "cover", alt = user.name })
```

- `placeholder` shows while the image loads and if it can't. It takes an app
  asset, a small `data:` image or a sandbox `file://` URI. It also works for
  `file` and the other sources.
- A `*.` entry covers the name itself and everything below it. Redirects, five at
  most, must stay on `https` and on the listed hosts.
- `maxDownloadBytes` is 8 MiB. Larger files are refused. Decoded images are
  sampled down to 2048 pixels on the longer side.
- The disk cache keeps the images used last, up to `maxDiskBytes`, 100 MiB on
  Android and 160 MiB on iOS. iOS doesn't store a single image above about a
  twentieth of that. Decoded images share 24 MiB of memory with stored files.
- `Cache-Control`, `Expires`, `ETag` and `Last-Modified` decide when the server is
  asked again. An old copy shows at once and changes if the server has a new one.
  With `no-cache` or `must-revalidate` the server answers first. `no-store` keeps
  nothing. An image that is already decoded serves up to a minute without a check.
- Without a network, stored images still show, except those that must be checked.
- A failed image rests for 10 seconds. It then loads again the next time its node
  updates or shows. The log names the host and the reason, not the address.
- Rows with the same source share one download. It stops when no view needs it.
- Requests carry no cookies and no headers of the app. For a private image use a
  signed URL, or download it with `@perigee/http` and show it by `file`.
- At logout call `PerigeeImageSources.clearRemote()`.
- For a development server pass the app's debug flag as `allowHttpLocalhost`. The
  platform must allow it too, with a network security config on Android and
  `NSAllowsLocalNetworking` on iOS.

## WebSocket

Select `crates/perigee-plugin-websocket`, invoke `perigee_ffi::platform_websocket!()` and accept
`Arc<dyn platform_websocket::PlatformSockets>` as `sockets`:

```rust
let transport = PlatformTransport::new(Arc::new(platform_websocket::HostSockets(sockets)));
let websocket = WebSocketPlugin::builder(Arc::new(transport), Arc::new(SystemClock::new()))
    .allow_host("*.example.org")
    .allow_ws_localhost(debug)
    .build();
```

Include `HostSockets.kt` or `HostSockets.swift` and pass `HostSockets()` to the factory. Android
needs `android.permission.INTERNET`. Declare `@perigee/websocket` 1.0 and grant
`websocket.connect` to the intended pack only.

```lua
local socket = websocket.connect({
    url = "wss://chat.example.org/room",
    reconnect = {},
    pause_in_background = true,
})
socket:events(function(event)
    if event.type == "open" then
        socket:send({ text = "hello" })
    elseif event.type == "message" then
        show(event.text or event.data)
    elseif event.type == "closed" and not event.will_reconnect then
        leave()
    end
end)
```

- Only `wss` to an allowed host works. `allow_ws_localhost` adds `ws` to the device itself. Pass
  it the same flag as `EngineConfig::debug`.
- Events arrive in order and none is dropped. A slow listener slows the server down.
- An `error` always comes before its `closed`. Code 1006 means that neither side gave a reason.
- `reconnect` waits 1 s after the first failure, then twice as long each time up to 60 s, always
  shortened by up to half at random. A connection that lasted 10 s starts over. The socket gives
  up when the server breaks the protocol, sends too large a message or answers with a 4xx status
  other than 408 and 429.
- `send` returns false while no connection is open. Nothing is kept for the next connection, so
  send again after `open` what the server still needs.
- `pause_in_background` closes the connection while the app is away, without an `error`.
- A quiet connection is checked with a ping after 30 s. It ends if nothing comes back in 10 s.
- The socket ends with the scope that called `connect`, or with its `events` subscription.

A message may hold 4 MiB unless `max_message_bytes` says otherwise, up to the 8 MiB that the host
allows. A pack also needs room for it in its VM. `max_message_bytes`, `max_send_bytes` and
`max_sockets` on the builder change the limits for everyone. Compression isn't supported.

Another Rust plugin takes `Arc<dyn perigee_sdk::WebSockets>`. The host passes it
`Arc::new(websocket.client())`. The same hosts and limits apply, and the pack needs no grant.

In tests, `testing::FakeServer` is a transport that answers in memory. Use `next` to look at a
request and `accept` it or `refuse` it. After moving a `ManualClock`, call `client().time_changed()`.

## App state and clock

`ui.env.app_state()` and `ui.env.is_24_hour()` need no host code. `PerigeeViewSurface` follows
the app's activities, and `SurfaceHost` follows the `UIApplication` notifications and fills in
both fields on every offer. A dialog, a system panel, rotation or another activity of the same
app leaves the state `"active"`. So does a return before Android has stopped the activity, which
can take a few seconds. The clock is read again on each return.

## Clipboard

`system.copy_text` needs the `system.clipboard.write` grant and `system.read_text` needs
`system.clipboard.read`. Grant reading only to packs with a paste feature.

```lua
local code = ui.await(system.read_text()) -- string?
```

The result is `nil` when the clipboard is empty, holds something other than text or can't be
read. Text above 64 KiB raises a `limit` fault.

- Call `read_text` only for something the user did, such as tapping Paste. Android shows a notice
  for every read, and iOS may ask for permission. Never read on a timer or because `app_state()`
  became `"active"`. Android also refuses apps without window focus, which arrives after that.
- Hosts read the clipboard only inside `readText()` and keep nothing. Custom `SystemActions`
  must do the same.
- In headless tests, `MockSystemActions::set_clipboard(Some("48213"))` stands for text copied in
  another app. `RecordedSystemCall::ReadText` counts the reads. Send an `Env` with another
  `app_state` or `is_24_hour` to test how a pack reacts.

## App settings

Once the user has refused a permission for good, a request returns `denied` without a prompt.
Offer a button that opens the app's own settings. It needs the `system.open` grant.

```lua
ui.await(system.open_app_settings({ page = "notifications" })) -- boolean
```

| `page` | Android | iOS |
|---|---|---|
| `details` (default) | App info, with all permissions | The app's settings |
| `notifications` | Notification settings | Notification settings |
| `promoted_notifications` | Promoted notifications, from Android 16 | Notification settings |

A page that the device lacks opens the default one. The result is false if nothing opened. Jobs
without UI get an `unavailable` fault. The call returns before the user changes anything, so read
the status again when `app_state()` becomes `"active"`. Custom hosts add `openAppSettings(page)`.
`MockSystemActions` records `RecordedSystemCall::OpenAppSettings`.

## Fingerprint, face or screen lock

`confirm_device_owner_status` shows the system's prompt. It needs the `system.auth` grant and a
declaration in the app. Without the declaration Android shows no prompt.

- Android: add `<uses-permission android:name="android.permission.USE_BIOMETRIC"/>` to the
  manifest. The user isn't asked for it.
- iOS: add `NSFaceIDUsageDescription` to `Info.plist`, with the reason that the user reads before
  the first use of Face ID.

```lua
local status = ui.await(system.confirm_device_owner_status({ reason = "Open the vault" }))
```

| Status | Meaning |
|---|---|
| `passed` | The user confirmed with a fingerprint, their face or the screen lock |
| `cancelled` | The user closed the prompt or didn't answer it for two minutes |
| `no_lock` | The device has no screen lock |
| `unavailable` | The device can't ask, or the Android permission is missing. The log says which |

## Device keys

Wrap `AndroidDeviceKeyProvider(context.noBackupFilesDir, alias)` or
`PerigeeKeychainKeyProvider(service: service, account: account)` in
`HostDeviceKey`. Use one alias or service and account per store and generation.
Keep the store out of backups. Android wraps the master with a Keystore AES
key. Keychain access requires an unlocked device. iOS runs most background jobs
while it is locked, so give the key of a store that they open
`availableWhileLocked: true`. The master crosses into Rust when opening the store. Propagate failures and keep the store closed.

The PGD1 envelope uses a fresh 24-byte OS nonce, a keyed BLAKE3 output stream
and an independent keyed BLAKE3 tag over the length-prefixed storage key,
version, nonce and ciphertext. This custom format has no external security
review. It does not detect deletion or rollback. To rotate, migrate to a
new store under a new alias, publish it atomically and retire the old key
only after verification.

## Signing keys

`@perigee/crypto` makes Ed25519 keys and signs with them. A pack names a key and never sees it.
Select `crates/perigee-plugin-crypto` and grant `crypto.sign`:

```rust
let cipher = DeviceKeyCipher::new(&HostDeviceKey(key))?;
let secrets = SecretFile::new(dir.join("keys.json"), Arc::new(cipher));
builder.plugin(CryptoPlugin::new(Arc::new(secrets)))
```

```lua
local crypto = require("@perigee/crypto")
local key = ui.await(crypto.create_key({ name = "device" })) -- { public_key, created }
local signature = ui.await(crypto.sign({ name = "device", text = challenge }))
```

- Public keys and signatures are base64url without padding. `sign` takes `text`, or bytes as
  `base64` in either alphabet.
- `create_key` never replaces a key. It returns the one that is there with `created = false`.
- Any pack with the grant can use every key of its `CryptoPlugin`. To keep two packs apart, give
  each its own file.
- For a job, register the plugin with the same file in the job's engine too. The app and its jobs
  must run in one process.
- On iOS, a key with `availableWhileLocked` still can't be read between a restart and the first
  unlock. `DeviceKeyCipher::new` fails then, so let the host end the job with `retry`.
- Keep the file out of backups. A key that was restored on another device can't be read, and every
  call but `delete_key` raises `unavailable` for it. Delete it, make a new one and register that.
- A key is in the app's memory while it signs. The Secure Enclave and older Android versions have
  no Ed25519.

Other Rust plugins can keep small secrets the same way. Take an `Arc<dyn SecretStore>` from
`perigee-sdk`, and use its `MemorySecrets` in tests.

## Local notifications

Select `crates/perigee-plugin-notifications`, add it and `perigee-types` to the
bridge, invoke `perigee_ffi::platform_notifications!()` and accept
`Arc<dyn platform_notifications::PlatformNotifications>` as `client`.
Register `NotificationsPlugin::new(Arc::new(platform_notifications::HostNotifications(client)))`.
Declare `@perigee/notifications` 1.0 and grant `notifications.use` to the
intended pack only. Use one app-owned namespace for IDs.

- Android apps include `perigee-notifications` and the optional
  `HostNotifications.kt`. Add `android.permission.POST_NOTIFICATIONS` to the
  manifest. For promoted notifications on Android 16 add
  `android.permission.POST_PROMOTED_NOTIFICATIONS`. For scheduled delivery and
  for event buttons add these under application:

  ```xml
  <receiver android:name="dev.perigee.notifications.NotificationAlarm" android:exported="false"/>
  <receiver android:name="dev.perigee.notifications.PerigeeNotificationActionReceiver" android:exported="false"/>
  ```

  For timed notifications add `android.permission.RECEIVE_BOOT_COMPLETED` and
  this receiver. The system reaches it although it isn't exported:

  ```xml
  <receiver android:name="dev.perigee.notifications.PerigeeNotificationFramesReceiver" android:exported="false">
      <intent-filter>
          <action android:name="android.intent.action.BOOT_COMPLETED"/>
          <action android:name="android.intent.action.MY_PACKAGE_REPLACED"/>
          <action android:name="android.intent.action.TIME_SET"/>
          <action android:name="android.intent.action.TIMEZONE_CHANGED"/>
      </intent-filter>
  </receiver>
  ```

  Create one `AndroidNotifications(application, MainActivity::class.java, R.drawable.ic_stat)`
  with a trailing lambda returning the resumed Activity or null. Pass it to
  `HostNotifications`. Forward `onRequestPermissionsResult` to
  `permissionResult(requestCode)`. Import `dev.perigee.notifications.tap`
  and call `notifications.tap(intent, host)` in both `onCreate` and
  `onNewIntent`. Set up the process host in Application.onCreate, register
  `AndroidNativeBridge(host).activityCallbacks()` with the application and use
  `BackgroundEventDispatcher` from `perigee-view`. A post with `at_ms` is lost at
  reboot. Timed notifications aren't.
- iOS apps link `PerigeeNotifications` and include `HostNotifications.swift`.
  Retain one `HostNotifications`. Install a UNUserNotificationCenter delegate
  before launch finishes, forward every response to
  `adapter.host.tap(response, host: host)` and complete the delegate callback.
  Forward the scene connection notification response there too. An event button
  may launch the app in the background, so start the engine only once a scene
  connects. Set the app's own notification categories before the first post.
  Choose foreground presentation in `willPresent`. Local notifications need no
  push entitlement or usage string.

Use the process NativeIntegrationHost with a nonzero queue and its default
clock. Attach its event consumer when the authorized UI can receive links.
Forward `@perigee/notifications/tap` through the app's ordered link handler
to `nav.enqueue_deep_link(payload.route, payload.params)`. Validate the route
and current account first. Do not coalesce links as screen input. A token
is consumed once across repeated callbacks. A full or closed host rejects
delivery. Cold taps expire after five minutes. There is no crash replay.

Await `status()` or `request()` for `granted`, `denied` or iOS `undetermined`.
Only request from UI. Await `channel({id="updates", name="Updates"})`
before posting. Channels also take a `description` and `silent=true` for no
sound or vibration. Android fixes those sounds when it creates the channel, so
use a new ID to change them. iOS ignores channels.

Await `post({id="news", channel="updates", title="News",
body="Open to read", route="inbox", params={section="new"}})`. Optional
`at_ms` is Unix time in milliseconds. Posting the same ID replaces it.
Check the returned boolean. Use `cancel({id="news"})` to retire an ID.
Reuse up to 48 IDs and channels. Params allow 16 string pairs, 1 KiB total.

| Optional field | Android | iOS |
|---|---|---|
| `big_text`, `lines` (up to 20) | Expanded text. `lines` wins over `big_text` | Longer body |
| `sub_text` | Sub text | Subtitle |
| `short_text` | Status chip on Android 16 | Ignored |
| `countdown_to_ms` | Timer that counts down to this Unix time | Ignored |
| `only_alert_once` | Replacing it makes no sound | Same while it is shown |
| `ongoing` | "Clear all" keeps it | Ignored |
| `timeout_ms` | Removed after this duration | Ignored |
| `auto_cancel` | A tap retires it. On unless set to false | Always retired |
| `title_tone`, `body_tone` | Meaning of a part of the text, coloured by Android 17 | Ignored |
| `progress` | Progress bar | Ignored |
| `actions` (up to 3) | Buttons | Buttons |

`progress` takes whole numbers: `value` and `max` (100 by default),
`indeterminate`, or `from_ms` and `to_ms`. The host turns a time range into a
position each time it draws the notification. It doesn't redraw by itself.
`segments` are lengths that add up to `max`. `points` are positions on the bar.
Android 16 draws them in place of the expanded text. Older versions draw a
plain bar.

`progress.promoted` asks Android 16 to promote the notification, which also
makes it ongoing. Elsewhere, or when the user turned this off, it posts as a
standard one. `promoted_status()` returns `supported` and `allowed`.

Android 17 can colour text and marks by their meaning: `info`, `safe`, `caution` or `danger`. The
system picks the colour. Older versions ignore tones, so the words must say the same.

```lua
local title = "Physics · 72%"
local from, to = string.find(title, "72%", 1, true)
if from and to then
    ui.await(notifications.post({
        id = "class", channel = "updates", title = title, body = "Room 204",
        title_tone = { from = from, to = to, tone = "danger" },
        progress = {
            value = 40, segments = { 40, 60 }, segment_tones = { "safe", "none" },
            points = { 75 }, point_tones = { "caution" },
        },
    }))
end
```

`from` and `to` are the positions of the first and last byte, as `string.find` returns them, and
must not split a character. `segment_tones` and `point_tones` have one entry for each segment or
point, with `none` for no tone. A bar without `segments` takes one entry. Android colours the
expanded text only where it shows `title` or `body`, not in `big_text` or `lines`.

A button of kind `route` opens the app with its own `route` and `params`,
through the same tap channel as the body. A button of kind `event` never opens
the app or starts an engine. The host stores the press, even when no process
is alive. On Android the notification stays until the pack cancels it. With
`dismiss = true` on the button, Android takes it down as soon as the press is
stored, even while the app is closed. iOS always does. A `route` button can't
have `dismiss`, since `auto_cancel` covers it.

```lua
notifications.watch_events(function()
    ui.spawn(function()
        for _, event in ui.await(notifications.drain_events()) do
            handle(event.id, event.action, event.params, event.at_ms)
        end
    end)
end)
```

`watch_events` reports presses that wait when it opens and each later one.
`drain_events` removes them before it returns, so each press arrives at most
once. A crash after that loses it. The host keeps the newest 64. Jobs can
drain them too. Tests can use `testing::FakeNotifications` from the plugin,
which acts out taps, presses and the alarms of timed notifications.

### Which notification opened the app

```lua
notifications.watch_opened(function(opened)
    -- opened.id, .source ("local" or "push"), .action?, .route?, .params, .at_ms
end)
```

It reports the tap that started the app when it opens, then each later tap, once
each. It needs no extra setup beyond `tap` above. The app's link handler still
gets the route and does the navigation. Jobs can't use it.

### Push messages

Push uses FCM on Android and APNs on iOS. It is optional: an app that leaves it
out links nothing from Firebase. Without it, or without its setup in the app
(no Firebase configuration, Google Play services or push entitlement),
`token()` gives nil, the watches stay silent and nothing fails.

Invoke `perigee_ffi::platform_push!()` in the bridge, accept
`Arc<dyn platform_push::PlatformPush>` as `push` and register the plugin with
`NotificationsPlugin::new(notifications).with_push(Arc::new(platform_push::HostPush(push)))`,
in the UI engine and in the job engine.

```lua
local token = ui.await(notifications.token()) -- { service = "fcm" | "apns", token }?
notifications.watch_token(function(token) send_to_server(token) end)
notifications.watch_messages(function()
    ui.spawn(function()
        for _, message in ui.await(notifications.drain_messages()) do
            handle(message.data, message.title, message.body)
        end
    end)
end)
```

- `watch_token` reports the token soon and again when it changes. `token` raises
  `unavailable` when registration fails, for example without a network. Send the
  token to your server on each report. It is an address, so don't log it.
- While the app is visible and `watch_messages` is open, the pack hears each
  message. Otherwise the host starts its push job, which calls `drain_messages`
  and usually posts a local notification. Both read the same store.
- The host stores a message before anyone hears of it, and returns each one at
  most once. A crash after `drain_messages` loses it. It keeps the newest 64.
- Values in `data` are text. Treat them as untrusted input.
- Delivery isn't guaranteed. Use a push as a hint to sync, and sync at start too.
- Open the watches in a scope, not inside a task.
- Tests can use `testing::FakePush`. `receive` stores a message and says whether
  the app or the job gets it.

**Android.** Include `perigee-push` and the optional `HostPush.kt`. Set up
Firebase with the string resources that `google-services.json` stands for, or call
`FirebaseApp.initializeApp` with options before `install`. Under application add

```xml
<service android:name="dev.perigee.push.PerigeePushService" android:exported="false">
    <intent-filter><action android:name="com.google.firebase.MESSAGING_EVENT"/></intent-filter>
</service>
```

Give the push job its own slot and install both in Application.onCreate, since a
message can start the process:

```kotlin
val jobs = AndroidJobs(this, mapOf("news" to 5570, "push" to 5571)) { job, hash, run -> /* … */ }
val push = AndroidPush(this) { jobs.wake(Job("push", "push", "", false, 0, 0), jobHash()) }
jobs.install()
push.install()
```

- In `onCreate` and `onNewIntent` call `notifications.tap(intent, host)` and, if
  that returns null, `push.tap(intent, notifications, host)`. It covers
  notifications that Firebase showed itself. Another app can send such an
  intent, so its `route` is as untrusted as a web link.
- A message with a `notification` part goes straight to the tray while the app
  isn't visible, and no job runs. Send data messages with high priority instead.
- Firebase registers at start. To wait for consent, set the
  `firebase_messaging_auto_init_enabled` meta-data to false and open the push
  streams later. Leave `firebase_messaging_installation_id_enabled` off, since
  `token` returns registration tokens.
- If packaging reports duplicate files from the Firebase libraries, copy the
  `resourcePackaging` excludes from [the fixture](../tests/native-host/android/module.yaml).
- Android holds back the jobs of an app that was never opened, and FCM sends
  nothing to an app after a force stop until the user opens it.

**iOS.** Link `PerigeePush` and include `HostPush.swift`. Add the Push
Notifications capability and the `remote-notification` background mode. Create
one `RemotePush` during launch:

```swift
let push = RemotePush { done in
    let job = Job(id: "push", handler: "push", input: "", network: false, intervalMs: 0, delayMs: 0)
    jobs.wake(job, hash: jobHash, done: done)
}
```

- Forward `didRegisterForRemoteNotificationsWithDeviceToken` to `registered`,
  `didFailToRegisterForRemoteNotificationsWithError` to `failed` and
  `didReceiveRemoteNotification` to `received(_:completion:)`.
- In the notification center delegate call `notifications.tap` and, if that
  returns nil, `push.tap(response, notifications:host:)`.
- Send `content-available: 1`, or no job runs. iOS suspends the app after about
  30 seconds, so give the job a deadline under 25. iOS limits how many silent
  messages it delivers, and delivers none after the user force-quits the app.
- iOS doesn't tell the message ID, so `id` is a new one.

### Timed notifications

`schedule_frames` hands Android a timetable of notifications. It shows them at
their times without the app or an engine, also after a reboot, an app update
or a new clock. iOS raises an `unsupported` fault for both calls.

```lua
local stored = ui.await(notifications.schedule_frames({
    group = "today",
    redraw_every_ms = 300000,
    frames = {
        { id = "class", from_ms = start, to_ms = stop, content = {
            channel = "classes", title = "Physics", body = "Room 204", route = "timetable",
            progress = { from_ms = start, to_ms = stop },
        } },
    },
}))
ui.await(notifications.clear_frames({ group = "today" }))
```

- A call replaces the whole group, up to 256 frames. Other groups and posts
  stay as they are, even with the same IDs. `cancel` retires posts only. An app
  can use 16 groups. One call carries at most 256 KiB of text and 10,000 values.
- A frame shows from `from_ms` until just before `expires_ms`, or `to_ms`
  without one. `content` takes the fields of `post` except `id` and `at_ms`.
- Frames with different IDs show together. One with the ID of a notification on
  screen replaces it without a sound. If two with one ID overlap, the later
  start wins.
- `redraw_every_ms`, at least 60000, moves a bar with `from_ms` and `to_ms`
  while it is on screen. There are no wakeups between frames.
- A frame that the user dismissed or tapped away stays away until the next frame
  or the next `schedule_frames`. The same goes for a button with `dismiss`.
- Alarms are inexact and can be late while the device idles. They are exact if
  the app already holds the exact alarm permission.
- The result is false for a channel that doesn't exist, which changes nothing.
  It is also false while notifications are off. That set is stored, and its
  later frames show once the user turns them on.
- Schedule again when the app starts. A force stop ends all alarms.

## Timed Do Not Disturb

Select `crates/perigee-plugin-dnd`, add it and `perigee-types` to the bridge,
invoke `perigee_ffi::platform_dnd!()` and accept
`Arc<dyn platform_dnd::PlatformDnd>` as `dnd`. Register
`DndPlugin::new(Arc::new(platform_dnd::HostDnd(dnd)))`. Declare `@perigee/dnd`
1.0 and grant `dnd.use` to the intended pack only.

```lua
local status = ui.await(dnd.status())
if status.supported and not status.granted then
    ui.await(dnd.open_access_settings())
end
local saved = ui.await(dnd.set_rule({
    name = "Classes",
    trigger_description = "During classes",
    windows = { { from_ms = starts, to_ms = ends, label = "Maths" } },
}))
```

- Times are Unix milliseconds and `to_ms` is excluded. A schedule holds up to
  256 windows. The name allows 128 bytes, the description 256 and each label 128.
- `set_rule` replaces the whole schedule. It returns false and keeps the old one
  without access. Windows that overlap or touch act as one, so Do Not Disturb
  stays on until the last of them ends. Android shows the label of the window
  that was open when it last checked.
- A rule that the user turned off stays off, and `set_rule` still returns true.
  If the user turns it back on, it resumes at the next start or end.
- `open_access_settings` needs a UI context. Read `status()` again when
  `app_state()` returns to `"active"`.
- Withdrawing access in the settings deletes the rule. Call `set_rule` again once
  `granted` returns. Also call it on launch, because Android drops alarms after a
  force stop or when the user withdraws exact alarms.
- iOS and Android 9 report `supported = false`. Every other call then raises an
  `unsupported` fault.

Android apps include `perigee-dnd` and the optional `HostDnd.kt`. Pass
`HostDnd(AndroidDnd(application, MainActivity::class.java))`. Android opens that
activity from the rule's settings. Add these to the manifest:

```xml
<uses-permission android:name="android.permission.ACCESS_NOTIFICATION_POLICY"/>
<uses-permission android:name="android.permission.RECEIVE_BOOT_COMPLETED"/>
```

Under application add the receiver. It handles its own alarm and re-arms after
the listed events, without starting an engine:

```xml
<receiver android:name="dev.perigee.dnd.PerigeeDndReceiver" android:exported="false">
    <intent-filter>
        <action android:name="android.intent.action.BOOT_COMPLETED"/>
        <action android:name="android.intent.action.MY_PACKAGE_REPLACED"/>
        <action android:name="android.intent.action.TIME_SET"/>
        <action android:name="android.intent.action.TIMEZONE_CHANGED"/>
    </intent-filter>
</receiver>
```

One alarm waits for the next start or end, and none after the last. It is inexact,
so a change can come some minutes late. It is exact if the app already holds an
exact alarm permission. The adapter never asks for one.

iOS apps link `PerigeeDnd` and include `HostDnd.swift`. No app can switch a Focus.

In tests, `testing::FakeDndActions` acts out access and the user's switch. Ask it
`is_active_at(ms)`, `active_label_at(ms)` or `next_transition_after(ms)`.

## Device calendar

Select `crates/perigee-plugin-calendar`, add it and `perigee-types` to the
bridge, invoke `perigee_ffi::platform_calendar!()` and accept
`Arc<dyn platform_calendar::PlatformCalendar>` as `calendar`. Register
`CalendarPlugin::new(Arc::new(platform_calendar::HostCalendar(calendar)))`.
Declare `@perigee/calendar` 1.0 and grant `calendar.use` to the intended pack only.

The app owns one local calendar. The user can hide it but can't edit its events.
No other calendar is ever read or changed.

```lua
if ui.await(calendar.status()) == "undetermined" then
    ui.await(calendar.request())
end
local changes = ui.await(calendar.sync({
    name = "Classes",
    color = "#1A73E8",
    time_zone = "Asia/Kolkata",
    from_ms = today,
    events = {
        { key = "maths-1", title = "Maths", start_ms = starts, end_ms = ends, location = "Room 4" },
        { key = "holiday", title = "Holiday", start_ms = day, end_ms = day + 86400000, all_day = true },
    },
}))
```

- `status` returns `granted`, `denied`, `undetermined` or `unsupported`. `request`
  returns `granted` or `denied` and needs a UI context. Without access `sync` and
  `remove` raise a `denied` fault.
- Times are Unix milliseconds and `end_ms` is excluded. All-day events start and
  end at midnight UTC, so one day is 86,400,000 ms.
- `sync` creates the calendar if needed, then makes it hold exactly these events
  from `from_ms` on. It matches them by `key`, writes only what differs and returns
  the counts `inserted`, `updated`, `deleted` and `unchanged`.
- Stored events that ended before `from_ms` always stay as they are. A given event
  that ended before then is skipped and not counted, unless its key still belongs
  to a stored event that ends at `from_ms` or later. That one moves.
- `color` is `#RRGGBB` or `#AARRGGBB`. Without it the calendar keeps its color.
- One call holds up to 1024 events and 256 KiB, field names included. Keys are
  unique and allow 256 bytes, the name 128. `time_zone` is an IANA name.
- If `sync` fails partway, call it again. It writes only the rest.
- `remove` deletes the calendar with its history, and returns false if there was
  none. Android keeps the calendar when the app is uninstalled or its data is
  cleared, so call `remove` on logout.

Android apps include `perigee-calendar` and the optional `HostCalendar.kt`. Create
one `AndroidCalendar(application)` with a trailing lambda returning the resumed
Activity or null. Pass it to `HostCalendar` and forward `onRequestPermissionsResult`
to `permissionResult(requestCode)`. Add these to the manifest:

```xml
<uses-permission android:name="android.permission.READ_CALENDAR"/>
<uses-permission android:name="android.permission.WRITE_CALENDAR"/>
```

iOS apps link `PerigeeCalendar` and include `HostCalendar.swift`. iOS has no
read-only calendar that an app can own, so `status` returns `unsupported` and every
other call raises an `unsupported` fault.

In tests, `testing::FakeCalendarActions` acts out the permission and keeps the
calendar in memory. Read it with `calendar()` or `event(key)`.

## Native log lines

A pack can read what the host and its plugins log, for example for a log page. Select
`crates/perigee-plugin-logs`. The host lists the `tracing` targets that packs may read. Lines of
other targets are never stored.

```rust
let book = LogBook::builder(Arc::new(SystemClock::new()))
    .allow("myapp_net", LevelFilter::DEBUG) // and `myapp_net::dns`
    .allow("Login", LevelFilter::INFO)      // lines of the native host
    .field("attempt")
    .build();
let _ = book.install();
let logs = LogsPlugin::new(book);
```

`tracing` has one subscriber per process, so create one book and keep it in a `OnceLock`. An app
with a subscriber of its own calls `book.event(event)` from it instead of `install`, for example in
`Layer::on_event`. Declare `@perigee/logs` 1.0 and grant `logs.read` to the pack with the log page
only. The grant covers lines of every pack's calls.

```lua
local call = http.request({ url = url })
local ok, response = pcall(ui.await, call)
for _, line in logs.read({ call = ui.call_id(call) }).lines do
    -- at_ms, level, target, message, fields, call
end
```

To follow the log, open a watcher in the page and read on from `next`. The watcher reports once and
then stays quiet until the next `read`, so a burst of lines wakes the pack only once.

```lua
local after = 0
logs.watch(function()
    repeat
        local page = logs.read({ after = after })
        after = page.next
        append(page.lines)
    until not page.more
end)
```

- The book is in memory. It keeps 500 lines, or what `max_lines` says, and at most 1 MiB. `missed`
  counts the lines that made room before the pack read them. IDs start again with the app.
- A message is cut at 1 KiB and a field at 256 bytes. A line has up to 8 fields.
- `call` is absent if no call caused the line.

### Secrets

- A structured field shows its value only if the host named it with `field`. Others read
  `[hidden]`, and so does every field whose name sounds secret. Log private values as fields, never
  inside a message.
- Messages are free text, so masking there is only a safety net. It hides queries and user info of
  URLs, bearer and basic credentials, JSON web tokens, private keys and what follows names such as
  `password`, `token` or `Cookie`. A value without quotes is hidden up to the end of the line.
- Add `redact` for what only the app knows, such as account numbers. Allow a library's target only
  after reading what it logs.

### Calls that leave their thread

Lines logged in `Module::call`, a worker job or the start of deferred work name their call. A plugin
that continues elsewhere takes it along:

```rust
runtime.spawn(with_call(async move { /* .. */ })); // a future, whichever thread polls it
let call = current_call();
thread::spawn(move || { let _scope = enter_call(call); /* .. */ });
```

### Lines of the native host

Invoke `perigee_ffi::platform_logs!()` and call `platform_logs::connect(book.clone())` once. Then
Kotlin and Swift write with the generated `hostLog(level, target, message)`. In a callback of a
plugin the line names the call, as long as the host stays on that thread.

## Insights

`crates/perigee-plugin-insights` finds out what an app spends its time on, also on the devices of its
users. It measures by itself: packs and plugins need no changes.

```rust
let insights = Insights::builder(Arc::new(SystemClock::new()), files.join("insights"), debug)
    .label("app", "1.4.0")
    .open();
builder.plugin(InsightsPlugin::new(insights.clone()))
```

`debug` is the flag that `EngineConfig` has. Create one `Insights` per process and keep it in a
`OnceLock`. The folder belongs to the plugin alone, and only one process may use it.

| What | When | Examples |
|---|---|---|
| Spans | Always | Builds, events, effects, tasks, subscriptions and module calls, with run and wait time apart |
| Stages, frames, faults | Always | `perigee.layout`, missed frames, `limit/event` |
| Functions and stacks | Runs with details | Which Luau functions ran, looked up every 5 ms |
| Timeline | Runs with details | The last 512 spans |

A span is named after its place in the code, such as `event main.luau:12 save`, `build nav.marks` or
`module @perigee/http.request`. Name a piece of work of your own with `ui.span`. It returns what the
function returns, may wait in a task, and costs next to nothing when nobody measures.

```lua
local marks = ui.span("parse_marks", function() return parse(body) end)
```

When a script runs too long or out of memory, the engine stops it and everything that was running
counts as failed. So the report names the code next to the fault, also in runs without details. If
nothing had begun, a span such as `turn data main.luau:12 total` says why the turn ran and where it
was.

Time comes in three parts:

| Part | Fields | What it means |
|---|---|---|
| CPU | `cpu_ms`, `cpu_p95_ms`, `cpu_max_ms` | The code computed. `limits.turn_ms` counts this |
| Blocked | `blocked_ms` | It held its thread for a disk, a network, a lock or other threads |
| Waiting | `wait_ms`, `wait_p95_ms` | It held no thread, such as in `ui.await` or a queue |

`total_ms` is CPU and blocked time. Compare `cpu_max_ms` of the stage `perigee.vm` with
`limits.turn_ms` to see how close turns come. Stages always have CPU time. Spans have it in runs with
details only, because reading that clock is a call into the system.

### Settings

Every run of a debug build gets details, and 1 of 100 runs of a release build. Change that in code
with `settings`, for one build with [`perigee build --tune`](#tuning), or on users' devices with
`@perigee/tuning`:

| Setting | Default | Range |
|---|---|---|
| `insights.enabled` | 1 | 0 or 1. 0 measures nothing |
| `insights.spans` | 1 | 0 or 1. 0 keeps stages, frames and faults |
| `insights.detail_rate` | 1 in debug, 0.01 in release | 0 to 1 |
| `insights.sample_interval_ms` | 5 | 1 to 1,000 |
| `insights.slow_ms` | 16.667 | 1 to 10,000. Longer work counts as slow |
| `insights.save_every_s` | 30 | 5 to 3,600. The first fault of each kind is saved at once |
| `insights.max_reports` | 8 | 1 to 64 |

### Showing and sending

Declare `@perigee/insights` 1.1. `insights.read` allows `status`, `summary` and `timeline`. The page
that sends reports or has the user's switch also needs `insights.manage`.

```lua
for _, span in insights.summary({ limit = 20 }).spans do
    -- pack, kind, name, count, failed, slow, total_ms, p50_ms, p95_ms, max_ms,
    -- cpu_ms, cpu_p95_ms, cpu_max_ms, blocked_ms, wait_ms, wait_p95_ms
end
```

The plugin sends nothing. A pack with the grant uploads the reports to a server of the app, best in a
[background job](#background-jobs):

```lua
for _, id in ui.await(insights.collect()) do
    local body = ui.await(insights.report({ id = id }))
    if body and upload(body) then ui.await(insights.discard({ id = id })) end
end
```

A report is JSON of at most 384 KiB. Those of many devices add up exactly, percentiles included:

```sh
cargo run -p perigee-plugin-insights --example merge -- reports/*.json
cargo run -p perigee-plugin-insights --example merge -- --stacks reports/*.json > stacks.folded
```

### Privacy

- Reports hold names from the code, times, counts and your labels. Arguments, results, messages and
  routes' parameters never get there. Don't put the user or a device ID in a label, and don't build
  the name of a `ui.span` from data.
- Offer a switch. `insights.set_enabled({ enabled = false })` stops at once, deletes everything
  collected and lasts across starts. Neither a build nor a tuned value turns it on again.
- Say in the app's privacy notes that it measures, before it sends anything.

### Cost

The engine thread only takes times and copies numbers. One other thread adds them up and writes
files. If that falls behind, measurements are dropped and the app goes on. `cargo run --release -p
perigee-plugin-insights --example overhead` prints the cost on a computer.

### Frames

Invoke `perigee_ffi::platform_insights!()` and call `platform_insights::connect(insights.clone())`
once.

On Android, start `FrameWatch` in `Application.onCreate`. It also saves when the app leaves the
screen, since the system may end the process there.

```kotlin
FrameWatch.follow(this, ::recordFrames, ::saveInsights)
```

iOS has no such report, so its `FrameWatch` runs with every refresh. Start it only where that is
worth it:

```swift
let frames = FrameWatch(
    report: { recordFrames(durationsUs: $0, missed: $1) },
    save: { saveInsights() })
if insightsDetailed() { frames.start() }
```

## Tuning

Limits of the engine and settings of plugins are numbers with a name: `limits.` and a field of
`Limits`, such as `limits.turn_ms` or `limits.plugins.@perigee/http.slots`, or a plugin's section, such
as `insights.detail_rate`. `crates/perigee-plugin-tuning` collects them from three places. The later
one wins:

1. The app's code.
2. The build: `tuning` in `perigee.json`, or `--tune` on the command line, which wins over the file.
3. What a pack saved on the device.

```json
"tuning": {
  "all": { "limits.turn_ms": 400 },
  "release": { "insights.detail_rate": 0.05 }
}
```

```sh
perigee run android my-app --tune insights.detail_rate=1 --tune limits.turn_ms=600
```

A build of your own sets `PERIGEE_TUNING="limits.turn_ms=400,insights.detail_rate=1"` while it compiles
the bridge. Read all of it before the engine starts:

```rust
let tuning = Tuning::builder(files.join("tuning.json"))
    .limits(my_limits())
    .allow("limits.turn_ms", 100.0..=1_000.0)
    .allow_all("insights", &perigee_plugin_insights::SETTINGS)
    .built_in(option_env!("PERIGEE_TUNING"))
    .open();
let admission = Admission::new(tuning.limits())?;
let insights = Insights::builder(clock, dir, debug).tuned(&tuning.section("insights")).open();
let live = insights.clone();
tuning.follow("insights", move |name, value| live.tune(name, value));
builder.plugin(TuningPlugin::new(tuning))
```

Packs can change only what `allow` names, within its range. The pack that gets the app's remote
settings declares `@perigee/tuning` 1.0 and gets the grants `tuning.read` and `tuning.write`:

```lua
local changed = ui.await(tuning.save({ values = { ["limits.turn_ms"] = 500 } }))
-- changed.applied: { "limits.turn_ms" }, changed.next_start: {}
```

- **At once**, from the next turn on: `limits.turn_ms`, `limits.turn_elapsed_ms`, both `first_turn`
  limits, and sections with a `follow`. All settings of insights are such.
- **From the next start on:** every other limit. Memory, queues and workers are divided up when the
  engine starts, and the app may already use more than a lower number allows.
- `save` takes all numbers or none, and refuses limits that don't fit together. `reset` forgets them.
- If the app starts three times without a working screen, the next start drops the saved numbers, and
  `status().reverted` is true. So a bad number from a server can't lock users out.

## Background jobs

Select `crates/perigee-plugin-background`, add it, `perigee-types` and
`perigee-core` to the bridge and invoke `perigee_ffi::platform_background!()`.
Include the matching optional HostBackground source with the generated
bindings. For the UI engine accept `Arc<dyn platform_background::PlatformBackground>`
as `scheduler` and register
`BackgroundPlugin::new(Arc::new(platform_background::HostScheduler(scheduler)))`.
Construct the native HostBackground with the process jobs instance and the
verified hash of the job bundle. Use a separate instance per bundle version.
Declare `@perigee/background` 1.0 and grant the controlling pack
`background.use` and `background.manage`.

From a UI task, await `bg.register({id="news", handler="refresh", network=true,
interval_ms=14400000, input="new"})`. Check the boolean. The same ID replaces
a schedule. For one execution omit the interval and optionally pass
`delay_ms`. The minimum periodic interval is 15 minutes. The maximum delay
or interval is 365 days. Use at most eight fixed IDs per app. IDs and handler
names allow 1–64 ASCII letters, digits, dots, underscores and hyphens. Input
is a UTF-8 string up to 4096 bytes. Keep secrets out of persisted schedules.
Await `bg.list()` for schedule state and the last completion time in Unix
milliseconds, result and safe error code. Completed one-offs keep their last
record until replacement or `bg.cancel({id="news"})`. Await cancellation too.

Use the public bridge in [the fixture](../tests/native-host/bridge/src/lib.rs)
as a starting point. Its worker export takes a ScheduledJob, pinned hash,
PlatformJobControl and selected service clients. Build a fresh engine with
`renderer: None`, shared process Admission and the job bundle provider.
Pass the builder, job, hash, current explicit GrantSet, deadline in milliseconds
(1–300000) and control to `platform_background::run`. It installs the
invocation plugin, checks the verified hash, starts one owned headless context
and joins the engine on exit. A changed bundle returns `incompatible`.
When the engine refuses or stops the job, `JobOutcome.detail` says why, for example
``can't import `@perigee/files`: missing grant `files.use` ``. Write it to a private log
only: outside debug builds it hides what a script threw, but debug builds show it.
Scripts, job records and plugin observers get the safe `error` code alone. A host with
its own engine gets the same message from `Observer::headless_failed`.
Register again after validating the new handler. Allow only the grants
needed by the handler, including `background.use` to finish. Recheck user
authorization on wake. Stop active jobs and cancel schedules on logout.

With `perigee-plugin-ota`, don't choose `OtaPlugin` as the job engine's bundle
provider. Resolving there spends a trial attempt that a job can't confirm as
healthy, so the next UI launch would roll the update back. Use the read-only
provider, which never changes OTA state:

```rust
let bundles = ReadOnlyOtaProvider::with_bundled_bytes(Some(ota_dir), bundled, Some(hash.clone()));
let builder = builder.plugin(bundles.clone()).provider(ReadOnlyOtaProvider::PROVIDER);
let outcome = platform_background::run(builder, job, &hash, grants, 20_000, &*control);
let ran = bundles.last_resolution();
```

In the UI process, `ota.read_only_provider(Some(hash))` does the same. A pinned
bundle loads even while it is a staged trial. If it is missing, broken or
incompatible, the bundled pack loads instead, `fell_back_to_bundled` is true and
`run` returns `incompatible`. To accept the bundled pack, check that it has the
handler and call `run` again with `resolved_hash`. Without a pin the provider
loads the promoted bundle and ignores a staged trial.

The [strict entry](../tests/native-host/lua/job.luau) dispatches
`input().handler` through a fixed table, awaits service calls, then calls
`bg.finish({result="success"})`, `retry` or `failure` once. The empty
region creates no native nodes. No Activity, scene or frame acknowledgement
is involved. Stopping retires delivery rights. A remote write may already
have happened, so keep handlers idempotent.

### Android

Include `perigee-background`. Add `android.permission.RECEIVE_BOOT_COMPLETED`
and, for network constraints, `android.permission.ACCESS_NETWORK_STATE`.
Add INTERNET separately if the app uses the network. Under application add

```xml
<service android:name="dev.perigee.background.BackgroundService"
    android:permission="android.permission.BIND_JOB_SERVICE" android:exported="true"/>
```

In Application.onCreate, install one instance with stable, app-reserved
JobScheduler numbers. The [fixture](../tests/native-host/android/src/MainActivity.kt)
shows cold startup, including the notification client.

```kotlin
val jobs = AndroidJobs(this, mapOf("news" to 5570)) { job, hash, run ->
    val answer = runJob(job.wire(), hash, JobControl(run), HostNotifications(notices))
    Outcome(answer.result, answer.error)
}
jobs.install()
```

Jobs are persisted across reboot. Android controls timing and backoff.
JobService requests rescheduling for retry. Failure and success both finish
the current execution without requesting a retry. The next periodic run remains.

`jobs.wake(job, hash)` runs a job now, for example for a push message. It needs a
slot of its own. If the job already runs, one more run follows it.

### iOS

Link PerigeeBackground. Enable Background Modes → Background processing,
add `processing` to UIBackgroundModes and list each full identifier in
BGTaskSchedulerPermittedIdentifiers. Retain one instance and call install
once in application launch before returning from didFinishLaunching.
Handle a false return as a configuration error.

```swift
let jobs = BackgroundJobs(slots: ["news": "org.example.app.news"]) { job, hash, run in
    do {
        let answer = try runJob(job: job.wire(), hash: hash, control: JobControl(run),
                                notifications: notifications)
        return Outcome(answer.result, error: answer.error)
    } catch { return Outcome("failure", error: "host") }
}
let installed = jobs.install()
```

BGProcessingTaskRequest only sets an earliest start and network requirement.
The OS chooses whether and when to run. There is no guaranteed interval.
Periodic and retry requests are submitted again on completion. A retry reports
an unsuccessful execution. Expiration signals cancellation to the worker.

`jobs.wake(job, hash:done:)` runs a job now, for example for a push message. It
needs no slot and stops after 25 seconds. If the job already runs, one more run
follows it. Jobs run one at a time.
