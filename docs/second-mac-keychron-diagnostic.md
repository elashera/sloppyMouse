# Second-Mac Keychron Diagnostic Report

**Date:** 2026-10-23. **Status:** the Keychron produces post-quarantine `activity` events on the second Mac. The intermittent `IOHIDManagerOpen` failure was caused by Karabiner-Elements seizing the keyboard, not by Input Monitoring. Integrated mouse following was pending at that point; the later typing-based trial is recorded below. This is a historical investigation, not the current setup guide. See [connection-following setup](follow-connection.md) and [current evidence](evidence.md).

This report records the local configuration, code changes, hardware evidence, and verification performed while diagnosing `mac-secondary`. It intentionally excludes pairing-key contents, typed text, serial numbers, and raw device paths.

## Configuration used

| Item | Value |
|---|---|
| Second Mac host ID | `mac-secondary` |
| Second Mac mouse channel | 2 |
| Peer host ID | `mac-personal` |
| Peer mouse channel | 1 |
| Peer address | `192.168.1.78:24873` |
| Second Mac address observed during setup | `192.168.1.107` |
| Local listener | `0.0.0.0:24873` |
| Pairing key | Existing user-supplied file copied byte-for-byte to `.local/pair.key`, mode `0600`; no replacement key was generated. |

The resulting `.local/agent.json` passed configuration validation. These files remain gitignored and are not product source.

## What was observed

### Peer coordination

- The second-Mac agent authenticated successfully with `mac-personal`.
- The agents reached `baseline_ready` with ownership on `mac-personal`.
- Typing on the second Mac did not initially produce `follow_requested`, so the failure was isolated to native keyboard observation before attempting another physical mouse switch.

### Native Keychron observation

1. The original diagnostic observer opened successfully only after the current release executable was added to macOS **Privacy & Security > Input Monitoring**.
2. It reported Keychron `appeared` and `disappeared` presence events, but no `activity` event while using the original per-device callback registration.
3. After switching to a manager-level input callback, a content-free diagnostic run reported:

   ```text
   total=28, matched_device=28, keyboard_page=28, nonzero_keyboard=10
   ```

   This independently proves that the callback received values from the selected Keychron, that all observed values belonged to HID keyboard usage page 7, and that ten were nonzero key activity. The implementation did not extract or log key usages, key codes, or typed content.
4. That run did not emit the throttled `activity` JSON event because the values were received around the device appearance quarantine. The requested second typing pass occurred after the 90-second observer had already exited, so it is not evidence against the callback correction.

### Intermittent open failure: root cause

Initial observations (kept for the record):

- One diagnostic launch opened and captured the 28 values above; later launches of the same binary failed at `IOHIDManagerOpen` with `0xe00002c5`, also from Terminal.app.
- This was first misattributed to Input Monitoring authorization and to rebuilt ad-hoc binary identity. That hypothesis was wrong.

Diagnosis:

- `0xe00002c5` is `kIOReturnExclusiveAccess`, not `kIOReturnNotPermitted` (`0xe00002e2`).
- The unified TCC log for a failing launch showed `kTCCServiceListenEvent` with `authValue=2` (allowed), attributed to the launching Orca Terminal Host app.
- `ioreg` showed `Karabiner-Core-Service` holding a user client on the Keychron. Karabiner-Elements seizes devices for which "Modify events" is enabled, so the result depended on whether Karabiner had grabbed the keyboard at that moment.
- The corporate MDM PPPC profiles present on this Mac do not mention `ListenEvent`.

Resolution:

- After the user closed Karabiner-Elements, three consecutive launches opened and reported `baseline_present`.
- A 45-second run reported seven content-free `activity` events (at most one per second) after the quarantine while the user typed on the Keychron. `automatic_switch_eligible` stayed `false`.

Therefore the manager callback correction has physical post-quarantine evidence. Running the observer requires the Keychron not to be seized by Karabiner-Elements (disable "Modify events" for it, or quit Karabiner).

## Code changes under test

The current uncommitted change affects:

- `src/keyboard/macos.rs`
- `src/keyboard/macos_follow.rs`

Both observers now register `IOHIDManagerRegisterInputValueCallback` on the manager instead of registering `IOHIDDeviceRegisterInputValueCallback` separately on each matched device. Device identity filtering, the single-device guard, keyboard usage-page filtering, nonzero-value filtering, quarantine, throttling, and non-seizing behavior remain in place.

The temporary aggregate counters used during diagnosis were removed from the current workspace change after confirming the manager-level callback path on hardware.

`IOHIDManagerOpen` failures now name the cause: `0xe00002c5` reports exclusive access by another process (for example Karabiner-Elements) and explicitly says it is not a permission denial; `0xe00002e2` points to Input Monitoring. A unit test covers both messages and an unrecognized code.

## Checks performed

After the manager-callback change and before adding the temporary counters, all of these passed:

```sh
cargo test --locked --test keyboard --test keyboard_follow
cargo test --locked
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo build --locked --release
git diff --check
```

After removing the temporary counters again in the current workspace, these passed once more:

```sh
cargo test --locked --test keyboard --test keyboard_follow
cargo test --locked
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo build --locked --release
git diff --check
```

`cargo clippy --all-targets --locked --target x86_64-pc-windows-gnu -- -D warnings` could not be rerun in this session because the `x86_64-pc-windows-gnu` Rust target is not currently installed in the local toolchain.

After the error-message change, its unit test failed first (missing function), then passed; the full suite (57 tests), formatting, native Clippy, release build and `git diff --check` passed.

No automated test sent a mouse switch. No key content, pointer movement, or click was captured. No pairing, firmware, Logitech software, remote login, or permission bypass was performed.

## Evidence boundary

Confirmed on this second Mac:

- The existing pair key and reciprocal agent configuration authenticate with the first Mac.
- The selected Keychron appears through the non-seizing IOHID observer.
- The manager-level callback receives matched, nonzero keyboard activity from the physical Keychron.
- The observer emits post-quarantine `activity` events when the Keychron is not seized by Karabiner-Elements.

Not yet confirmed at the time of this diagnostic:

- The integrated-keyboard negative control in a retained trace for this Mac.
- `follow_requested` from `mac-secondary` and the resulting mouse channel 1 → 2 change.
- The complete reverse flow after the callback change.
- Windows cross-target verification for the current workspace state, until the local `x86_64-pc-windows-gnu` target is reinstalled.

## Subsequent typing-based trial

The integrated typing-based trial subsequently passed in both directions; see the "First integrated two-Mac trial" section of [evidence.md](evidence.md). Remaining: built-in-keyboard negative control during a run, sleep/wake, reconnect without typing, network loss and fast reversals.

The callback fix has hardware evidence for observation and for one supervised follow in each direction, not full robustness acceptance.
