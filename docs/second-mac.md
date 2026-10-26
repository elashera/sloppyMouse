# Validate the second Mac

**For integrated following without typing, use [connection-following setup](follow-connection.md).** The steps below remain isolated hardware diagnostics; passing them does not itself start the follower.

**Goal:** prove that this Mac can observe the Keychron and send the mouse back to the first Mac. These isolated checks do not activate automatic following. That requires the separately configured connection-following agent on both Macs.

Known user-confirmed mouse mapping: **first Mac = channel 1; second Mac = channel 2**. Keyboard profile numbers are not known and do not need to match those numbers. Do not change pairing or firmware.

## 1. Build a fresh checkout

Clone [elashera/sloppyMouse](https://github.com/elashera/sloppyMouse) using your own authorized GitHub login, then open its folder. Do not copy `.local/mac.json` from the first Mac.

```sh
gh repo clone elashera/sloppyMouse
cd sloppyMouse
cargo build --locked --release
cargo test --locked
mkdir -p .local
BIN=./target/release/sloppymouse
"$BIN" --help
```

Rust/Cargo 1.93.1 and Xcode Command Line Tools were used on the first Mac. If Cargo or the linker is missing, install the normal native toolchain first; this repository does not install tools or permissions automatically. Run these commands in a normal, unlocked user session. Keep the built-in keyboard/trackpad available.

## 2. Create this Mac's binding

1. Use the Keychron's original Bluetooth shortcut to select its already-paired profile for this Mac.
2. Move the mouse to **channel 2 with its physical button** for this initial setup. Verify both devices work locally.
3. Enumerate local interfaces:

```sh
"$BIN" enumerate
```

Find the Keychron's **Bluetooth keyboard collection** (`vendor_id: 13364`, `usage_page: 1`, `usage: 6`) and the Logitech's **Bluetooth mouse collection** (`vendor_id: 1133`, `usage_page: 1`, `usage: 2`). Confirm the actual names/product IDs; do not select by vendor alone. Several collections can share one path. Copy each exact `path` from **this run on this Mac** into the command below:

```sh
"$BIN" bind-bluetooth \
  --keyboard-path 'KEYCHRON_PATH_FROM_THIS_MAC' \
  --mouse-path 'LOGITECH_PATH_FROM_THIS_MAC' \
  --host mac-secondary \
  --group escritorio \
  --output .local/mac.json
"$BIN" check-config --config .local/mac.json
```

The placeholders must be replaced; they are not device paths. This command performs read-only mouse capability/identity queries and saves a new local binding. It never switches or pairs a device, overwrites a file, or guesses keyboard profiles. Expect `local_binding_created`, `mouse_channel: 2`, `switch_sent: false`. If the channel is different, stop and verify the mapping.

If the output file exists, inspect it rather than deleting it automatically; use a different output filename for a fresh binding. If `path_bound: true`, at least one device lacks a usable serial and reconnecting may invalidate that binding: re-enumerate and create a new file instead of guessing. The helper is specifically for Bluetooth standard keyboard/mouse collections, not receiver onboarding. An ambiguous/missing device or unavailable control interface is a blocker, not permission to select a different device silently.

## 3. Check the keyboard observer

```sh
"$BIN" observe --config .local/mac.json --seconds 60
```

- Wait at least two seconds, focus a normal editor, and type with the Keychron. The observer should print `activity` without keys/text; the editor must receive normal text.
- Type with the integrated keyboard: it must not produce Keychron activity. Avoid touching the Keychron during this negative control.
- Record baseline/arrival/activity separately. `baseline_present` or `appeared` is **not** intentional profile-switch detection. All current events are non-authorizing and cannot move the mouse.
- If there is no activity, check the normal macOS **Privacy & Security → Input Monitoring** permission for the launching terminal/application and restart it if necessary. Do not disable security controls. Silence alone does not prove permission or inactivity.
- `IOHIDManagerOpen failed (0xe00002c5)` means another process holds the keyboard exclusively, not a permission problem. Karabiner-Elements does this when "Modify events" is enabled for the Keychron: disable it for that device or quit Karabiner during the trial.

Repeat with native Bluetooth profile changes between the two Macs while the destination observer is running. Record whether it sees arrival, only first physical activity, or neither. These observations do not prove intentional profile switching. The current follower deliberately accepts settled connection/reconnection, not typing or inferred intent; the diagnostic `observe` command itself never authorizes a mouse switch.

## 4. Send the mouse back: channel 2 → 1

Leave the keyboard on this second Mac so you can operate its terminal. Confirm the first Mac is awake/unlocked and that mouse channel 1 is still paired to it.

**On the first Mac**, using its own local config, start this while the mouse is still on channel 2:

```sh
./target/release/sloppymouse watch-mouse \
  --config .local/mac.json --channel 1 --seconds 120
```

Both Macs need this repository version for `--channel`. If the first Mac is unavailable, manually checking the pointer there is useful user evidence, but not an agent confirmation. `watch-mouse` refuses to count a mouse already available at startup as a new arrival.

**On this second Mac**, run a read-only plan first:

```sh
"$BIN" switch-channel --config .local/mac.json --from 2 --channel 1
```

Expect `dry_run_no_switch`, `source_channel: 2`, `mouse_channel: 1`. Only then, while ready to lose mouse input on this Mac, send **one** command:

```sh
"$BIN" switch-channel --config .local/mac.json --from 2 --channel 1 --execute
```

Expected source output is `command_written_arrival_unconfirmed`: that is **not proof of arrival**. On the first Mac, check for `local_control_verified_after_unavailability` and verify that this physical mouse moves the pointer normally. The report has `request_correlated: false`; it verifies local control, not a network transaction.

**If anything fails:** do not repeat `--execute` blindly. Check both hosts, retain the error locally and recover with the mouse's original physical channel button. Do not modify pairing or firmware. The source can only command a mouse it currently controls.

## 5. Repeat the outward direction with destination evidence

With the mouse now on the first Mac/channel 1:

**Second Mac:**

```sh
"$BIN" watch-mouse --config .local/mac.json --channel 2 --seconds 120
```

**First Mac:**

```sh
./target/release/sloppymouse switch-channel --config .local/mac.json --from 1 --channel 2
./target/release/sloppymouse switch-channel --config .local/mac.json --from 1 --channel 2 --execute
```

Verify pointer operation on the second Mac. A successful first-Mac write without destination verification leaves arrival unconfirmed.

## Record the result locally

Copy this table into `.local/results.md`. Do not commit serials, paths, raw inventories or typed content.

| Check | Result / error / observer |
|---|---|
| macOS version and CPU architecture | |
| Mouse model, VID/PID and transport (no unique IDs) | |
| Read-only probe and new binding | |
| Keychron activity; normal local text delivery | |
| Integrated keyboard produces no Keychron activity | |
| Native profile change: arrival versus first activity | |
| Mouse 2 → 1: source write / destination control / pointer | |
| Mouse 1 → 2: source write / destination control / pointer | |
| Startup, reconnect, sleep/wake observations | |

`command_write_ms` measures only the write call. Observer `elapsed_ms` includes time waiting before the switch. Neither is end-to-end latency; do not subtract unsynchronized host clocks. Keyboard detection, coordination and mouse reconnection need separate measurements. The follower records separate request-correlated timing metadata; see [its timing boundaries](follow-connection.md#record-only-evidence-and-timings).

## Continue to integrated following

Check [existing evidence](evidence.md) and [platform/permission limits](hardware-tests.md), then use [connection-following setup](follow-connection.md). Coordination is implemented, but passing isolated diagnostics does not establish end-to-end following or robustness.
