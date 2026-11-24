# Technical findings and boundaries

## Connection-following policy update

The user now explicitly accepts connection/reconnection as the destination signal; human profile-switch intent is not required. Peer protocol 3 retains native stable-presence confirmations after 500 ms of ordinary connection stability (2 s after a clock discontinuity or ambiguous match), with fresh authenticated peer evidence and a single attempt per connection. Initial split peripherals can reconcile without typing. Both Macs must update; older typing-mode success does not validate this new physical behavior. See [the evidence ledger](evidence.md) for current user-reported success and remaining physical acceptance; protocol facts below are distinct from hardware coverage.

## What is supported by evidence

The local device reports **MX Master 3S**, VID/PID **046d:b034**, via Bluetooth Low Energy. On this Mac, the non-exclusive control interface answers HID++ 4.5 and advertises ChangeHost at runtime index 10, three hosts and current channel 1. The runtime index is an observation, **never a constant in the implementation**. This identifies the HID model/transport, not the retail SKU, receiver bundle, or compatibility of another MX Master generation.

The keyboard enumerates as **Keychron V1 Ultra 8K**, **3434:0c11**, Bluetooth Low Energy. Both devices expose local serials and registry identities; these remain private in `.local/`. Multiple usage collections share one physical path on macOS. The Keychron even has a mouse collection: matching a keyboard by name or merely a pointer/keyboard class would be unsafe.

## Protocol sources consulted

| Source | Verified fact | License / use |
|---|---|---|
| [mxswitch Python source, pinned revision](https://github.com/marcocosta97/mxswitch/blob/b2b6b5fb0d6bfe3732afc8fd85dfa5b19f2447c3/python/mxswitch.py) | HID++ framing, direct/receiver addresses, feature lookup and host-switch function; repository claims include configurations, not this project's physical validation. | [MIT](https://github.com/marcocosta97/mxswitch/blob/b2b6b5fb0d6bfe3732afc8fd85dfa5b19f2447c3/LICENSE). Read as a protocol reference, not executed or installed. |
| [Solaar ChangeHost setting](https://github.com/pwr-Solaar/Solaar/blob/e7304c4c451cc9bb4f206a914844525e67856a28/lib/logitech_receiver/settings_templates.py#L1295-L1318) | Feature 0x1814; read function 0, write function 1; zero-based host; no reply expected; do not persist this setting. | File header is GPL-2.0-or-later; [GPL text](https://github.com/pwr-Solaar/Solaar/blob/e7304c4c451cc9bb4f206a914844525e67856a28/LICENSE.txt). No Solaar code incorporated or runtime dependency. |
| [Solaar device identity queries](https://github.com/pwr-Solaar/Solaar/blob/e7304c4c451cc9bb4f206a914844525e67856a28/lib/logitech_receiver/hidpp20.py#L1821-L1870) | 0x0003 unit/model/transport information; 0x0005 name and kind. | Same source-only reference boundary. |
| [Solaar device-kind constants](https://github.com/pwr-Solaar/Solaar/blob/e7304c4c451cc9bb4f206a914844525e67856a28/lib/logitech_receiver/hidpp20_constants.py) | HID++ kind 3 is mouse; receiver slots can also contain keyboards and must not be trusted without checking. | No descriptor whitelist or source copied. |

This is an independently written Rust implementation of the protocol facts, not a port or bundled copy of either project. The project uses the MIT license; source references do not by themselves grant permission to copy GPL implementation code into MIT files.

### Request construction

A short report is 7 bytes starting with report ID `0x10`; a long report is 20 bytes starting with `0x11`. The next bytes are device address, feature-table index, and `(function << 4) | software_id`. Parameters follow and unused bytes are zeroed. Software IDs are nonzero and rotated between queries; full device/feature/function/tag correlation rejects unrelated notifications and stale responses. Each query has a bounded response deadline; unsupported (explicit index 0), timeout and device rejection are distinct outcomes.

Root feature index 0 resolves feature **identifiers** into runtime indices. Queries verify protocol via an echo ping, name/type via 0x0005, and unit ID via 0x0003 before looking up 0x1814. Its function 0 returns host count/current zero-based index. Function 1 receives the configured channel minus one. A successful write means only that the transport accepted the attempt; disconnection can occur before acknowledgement. There is **no retry** of a switch, including an ambiguous write failure.

Direct Bluetooth uses device address 255. A USB receiver uses an explicitly selected paired-device slot 1..6, not the receiver's identity as proof of the mouse. `probe` never scans/switches all slots. Before switching, the live queried unit ID and kind must match the bound mouse. Receiver support is experimental and untested, including Bolt versus Unifying, report collection access and channel pairing. The local device-information response advertises only BLE model B034; this is **not** proof that all other transports are impossible or usable.

## Keyboard evidence levels

| Observation | Meaning | What it cannot establish |
|---|---|---|
| Paired record in Bluetooth settings | A bonding relationship is stored. | Current connectivity, selected profile, recent input. |
| HID enumeration / arrival callback | The OS exposes a HID interface. | Intentional profile change; cached or incidental reconnection is possible. |
| Successful control exchange | This control path responds now. | Future ownership or arbitrary input delivery. |
| Device-specific input callback/header | This interface produced an input event here. | Why it connected, the native profile shortcut, human intent, or an immediate switch time. |

[Apple's device callback API](https://developer.apple.com/documentation/iokit/1588672-iohiddeviceregisterinputvaluecal) supports per-device input observation. The installed Xcode SDK declarations were checked directly. The implementation uses a matching IOHIDManager and callback on the exact bound device, opens with options 0 (non-seizing), tests only usage page 7 and nonzero activity, and does not extract/log key usages, text, or raw keyboard reports. Registry path is derived from the device's IOService, not a product-name match.

[Windows Raw Input](https://learn.microsoft.com/en-us/windows/win32/inputdev/about-raw-input) retains source-device identity. [GetRawInputData with RID_HEADER](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getrawinputdata) provides only the header: our code never requests RID_INPUT, RAWKEYBOARD, scan codes or characters. [Registration flags](https://learn.microsoft.com/en-us/windows/win32/api/winuser/ns-winuser-rawinputdevice) use INPUTSINK and DEVNOTIFY, **not** NOLEGACY or NOHOTKEYS. A hidden native message window is an API requirement, not a GUI. Default window processing remains intact.

[Keychron's original manual](https://www.keychron.com/pages/keychron-v1-ultra-8k-user-manual) describes native device switching. There is no evidence here that its shortcut is delivered to the OS. This implementation does not try to intercept it, infer profiles from key contents, or use firmware customization.

All `observe` events are diagnostic and non-authorizing. Startup and reconnection enter a two-second quarantine; diagnostic activity is coalesced to at most one event/second. Clock/power discontinuities also quarantine activity, but these heuristics are **not** a reliable intentional-profile-change detector. The implemented follower does not need to infer intent: its separate settled-presence signal and authenticated coordinator deliberately accept connection/reconnection. Raw enumeration, disappearance and diagnostic activity alone cannot authorize switching.

## Dependency decisions

| Dependency | Reason and tradeoff |
|---|---|
| `hidapi` 2.6.7 (MIT; bundled C HIDAPI separately licensed) | Small cross-platform control/enumeration API. macOS uses `macos-shared-device` to avoid seizure. Windows uses `windows-native` to permit Rust cross-checking without a Windows C compiler. Transport and report-access differences still require hardware tests. |
| `core-foundation-sys` 0.8.7 (MIT/Apache-2.0) + system IOKit | Minimal macOS FFI instead of a GUI framework. Explicit ownership/callback lifetime management is a review risk. |
| `windows-sys` 0.61.2 (MIT/Apache-2.0) | Direct documented Raw Input API; no low-level global key hook or input-forwarding dependency. |
| `clap`, `serde`, `serde_json`, `anyhow` (MIT/Apache-2.0) | CLI validation, explicit JSON configuration/events and contextual errors. No async runtime or discovery dependency; the follower uses standard-library TCP and the cryptographic dependencies described below. |

Exact versions/checksums are in Cargo.lock. No automatic updates or telemetry are performed by the binary. Cargo downloads dependencies during builds; that is not a runtime cloud requirement.

An important checked backend detail: [hidapi 2.6.7 Windows native write implementation](https://docs.rs/crate/hidapi/2.6.7/source/src/windows_native/mod.rs) returns zero for synchronous WriteFile success and can return a padded report length on asynchronous completion. The Windows-only wrapper normalizes these successful conventions while retaining errors and genuinely short nonzero writes. This is tested in isolation, not a claim of Windows hardware validation.

## Authenticated follower dependencies and protocol

[Snow 0.10](https://docs.rs/snow/0.10.0/snow/struct.Builder.html), MIT OR Apache-2.0 (MIT selected), implements [Noise NNpsk0](https://noiseprotocol.org/noise.html): X25519, ChaChaPoly and BLAKE2s with a random 32-byte pair secret. Explicit features select only the required RustCrypto primitives and OS randomness; default `std` enables optional ring in Snow 0.10 and unnecessarily required a MinGW C toolchain for Windows cross-checks, so it is not selected. Snow implements `core::error::Error` without that feature. This is library cryptography, not a custom cipher.

[getrandom 0.3](https://docs.rs/getrandom/0.3.4/getrandom/fn.fill.html), MIT OR Apache-2.0, uses OS randomness for pair secrets and session nonces. Transport adds strict framing/deadlines and encrypted Hello identity validation. Possession of the shared secret authenticates a peer; it is not a certificate-based machine identity. Request/session freshness and physical device ownership are application responsibilities. Dependencies and transitive versions are pinned by Cargo.lock.

The additive macOS adapter uses public IOHIDCheckAccess (IOKit hidsystem/IOHIDLib.h), IOHIDValueGetTimeStamp, mach absolute/continuous clocks, IsSecureEventInputEnabled and CGSessionCopyCurrentDictionary console/login flags. Console/login and secure-input checks do not prove screen-unlocked state. Clean presence changes preserve health epochs while resetting timestamp quarantine; wake/ambiguity changes invalidate them. No raw key data crosses the native signal channel.


## Persistent code pairing (execution acceptance pending)

The native pairing helper uses [opaque-ke 4.0.1](https://docs.rs/opaque-ke/4.0.1/opaque_ke/) (MIT OR Apache-2.0) with Ristretto255/TripleDH, SHA-512 and Argon2id. This adds password-authenticated exchange and associated cryptographic dependencies instead of treating a short code as the follower's high-entropy Noise PSK. HKDF-SHA256 separates the resulting pairing-channel key; the durable follower credential is freshly random. Existing follower protocol and manual key setup remain unchanged.

[Upstream's audit statement](https://github.com/facebook/opaque-ke#audit) refers to an older audited release with subsequent fixes, not an audit of 4.0.1 or this integration. The smaller `spake2` alternative was not selected because upstream retains audit/timing caveats; that is not a finding of an exploitable bug. The cost of OPAQUE is more dependencies and password-processing work, in exchange for an established PAKE implementation rather than custom cryptography. Exact versions/checksums are locked.

Native Bonjour discovery uses system APIs and provides untrusted candidate endpoints only. It introduces no cloud service, account or remote administration. Private app-support profiles avoid dependence on manual file transfer or on the app bundle's lifetime. See [the pairing guide](pairing.md) for persistence, cancellation and partial-commit limits.

## Secure Input and source-only control

Apple's [TN2150](https://developer.apple.com/library/archive/technotes/tn2150/_index.html)
describes Secure Event Input as protection against keyboard-event interception,
including when the enabling process is in the background. It is not a screen-lock
signal. The presence-only follower separates permitted registry/HID source control
from destination eligibility; it never disables Secure Input or bypasses TCC.
This policy change requires real locked-source acceptance. An awake locked session
and a sleeping/offline Mac are distinct availability cases.
