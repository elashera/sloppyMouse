# Manual hardware diagnostics

**Use already-paired Bluetooth keyboard profiles. Do not change pairing or firmware.** Keep a built-in trackpad/second pointer and the original physical mouse channel button available. Run in an unlocked, logged-in user session. No command in this runbook requires Logitech software or a remote login.

For automatic Mac ↔ Mac following, use [connection-following setup](follow-connection.md). For isolated Mac diagnostics, start with the shorter [second-Mac guide](second-mac.md), which uses `bind-bluetooth` and `switch-channel` so unknown keyboard profiles do not block a mouse-only test.

The named-destination procedure below is for fully configured profile/channel mappings. Its Windows commands are an unvalidated runtime procedure, not a compatibility claim.

## 1. Identify and bind each host separately

On macOS:

```sh
cargo build --locked
./target/debug/sloppymouse enumerate
./target/debug/sloppymouse probe --path 'PATH_FROM_ENUMERATION'
```

On Windows (PowerShell, native Rust toolchain):

```powershell
cargo build --locked
.\target\debug\sloppymouse.exe enumerate
.\target\debug\sloppymouse.exe probe --path 'PATH_FROM_ENUMERATION'
```

Select the exact local interface. Over Windows Bluetooth, prefer the enumerated Logitech vendor collection if the standard mouse collection cannot be opened; copy its usage page, usage and exact path into the local selector. Do not guess VID/PID from the example. Direct devices use `--device-index 255`; for a receiver, use only a deliberately selected known slot with `--device-index N`. `--report-id 17` requests long reports; `16` is an explicit alternative diagnostic, not an automatic switch retry. A timeout is not an unsupported-feature verdict.

Create a **separate local** config on each host from `examples/group.json`. Copy observed VID/PID, transport, usage collection and local serial or exact path. Set `expected_unit_id` to the mouse's own HID++ unit ID from `probe`, not the receiver serial. Keep the same logical group/device names, but never assume OS path/serial formats match. If the unit ID is missing/zero, or the correct control interface cannot be identified, stop: switching remains blocked rather than using a VID/PID fallback.

If you created `.local/mac.json` with `bind-bluetooth`, its destination map starts empty intentionally; no private binding is shipped with the repository. Before adding entries, physically verify which Keychron profile and mouse channel correspond to each host. The example `keyboard_profile: 2, mouse_channel: 3` is illustrative, not a tested mapping. Also add the local host's mapping so destination verification can check its channel.

```sh
./target/debug/sloppymouse check-config --config .local/mac.json
```

If serials are not unit-specific or multiple identical devices exist, test unplug/reconnect identity carefully. The CLI refuses zero/multiple matches. A serial alone is not cryptographic identity; a path can be ephemeral. Never broaden an uncertain binding to just VID/PID.

## 2. Observe the keyboard without moving the mouse

On each host (substitute `.exe` and its local config on Windows):

```sh
./target/debug/sloppymouse observe --config .local/mac.json --seconds 60
```

1. Start with the Keychron already active. Expect `baseline_present`, **not** activation.
2. Wait two seconds, focus a normal local editor, and type a harmless sentence on the Keychron. Expect coalesced `activity`; text must still appear normally in the editor. No character/key code may appear in diagnostic output.
3. Type on the built-in keyboard and another keyboard: no Keychron `activity` should result.
4. Use the Keychron's native Bluetooth profile control to move to B. Observe both hosts. A disappearance alone does not authorize anything.
5. At B, distinguish `appeared` from first `activity`. If arrival does not reliably track profile selection, record that fact; do not label it immediate activation.
6. Repeat B → A and reconnect the same profile without intentionally changing hosts. Repeat observer restarts, sleep/wake and screen lock/unlock. These must not be promoted to intentional activation.

All current events carry `automatic_switch_eligible: false`: this diagnostic never moves the mouse. The guard/throttle may suppress early activity; their values are policies, not measured detection latency. Do not use the native shortcut's absence as proof of failure: the keyboard may handle it entirely internally.

## 3. Isolated manual mouse switch and destination verification

Only after both bindings and destination channels are verified:

**On B**, before sending from A, start destination verification with B's config:

```powershell
.\target\debug\sloppymouse.exe watch-mouse --config .local\windows.json --seconds 60
```

If the mouse is already controllable at startup this command refuses to call that a new arrival. While waiting it sends only read/query probes; it cannot claim an absent mouse or issue ChangeHost. It requires a matching unit ID, mouse kind and B's configured channel before reporting `local_control_verified_after_unavailability`. Initial unavailability can also mean a transient read/permission problem, so this is local control evidence, **not** causal confirmation of a particular switch request.

**On A**:

```sh
# Read-only capability/identity validation and plan:
./target/debug/sloppymouse switch --config .local/mac.json --to windows

# This is the ONLY mutating command. It may disconnect the mouse immediately:
./target/debug/sloppymouse switch --config .local/mac.json --to windows --execute
```

Check B's independent report and verify the physical mouse actually moves/clicks locally. A's `command_written_arrival_unconfirmed` is not success at B. On any ambiguous write, do not blindly retry. If B does not receive the mouse, recover using the original physical channel button. No software pairing changes are performed.

Repeat in reverse: B issues `switch --to mac-personal --execute` while it controls the mouse, and A runs `watch-mouse`. For Mac ↔ Mac, use the same commands and distinct local bindings; there is no fixed main host. Validate both directions for your actual devices and transport; earlier Mac ↔ Mac observations do not establish Windows or receiver compatibility.

## 4. Record timing without inventing latency

| Segment | Required measurement | Current status |
|---|---|---|
| Keyboard detection | External timestamp of physical profile action vs destination arrival/first physical input; label which signal was usable. | Not measured. Observer `elapsed_ms` is since its process start, not switch latency. |
| Coordination | Authenticated request/response timings on a monotonic clock with request IDs. | Implemented in the follower, not these isolated commands; see [timing boundaries](follow-connection.md#record-only-evidence-and-timings). |
| Mouse reconnection | Source command attempt to verified destination control and real local pointer operation. | Not measured. `command_write_ms` is only write-call duration; `watch-mouse` elapsed time includes pre-switch waiting/probing. |

Do not subtract unsynchronized clocks from two hosts or report the 314 ms capability probe as switching latency. A synchronized external recording is needed to include the physical keyboard action and radio reconnection. Follower metadata measures narrower request-correlated intervals, not full end-to-end latency.

## Permissions and operating limits

- macOS: Input Monitoring may be required for the launching terminal/application or binary. The observer does not request permissions silently, change TCC, or use Accessibility event injection. If permitted by the user/administrator, grant the normal OS permission and restart. Open success or silence does not prove activity access; physical typing is the test.
- Windows: use an interactive desktop session. Secure desktop, UAC prompts, login screen, lock screen, Remote Desktop and corporate restrictions are unvalidated boundaries, not targets for bypass. Device access failures remain explicit.
- These isolated diagnostic commands have no network listener. The separate follower needs its explicitly configured peer/port permitted by local policy. Never disable a firewall to diagnose this tool.
- No privileged services or auto-start entries are installed. CLI observation exits after the requested duration; Ctrl+C stops the process and OS resources are released.
- No clipboard, file transfer, cursor-edge switching, input capture/forwarding, remote execution, pairing change, or firmware modification.

## Separate diagnostics from follower acceptance

The implemented coordinator uses settled connection/reconnection plus fresh authenticated peer evidence, never disappearance alone. These manual checks do not exercise that complete path. Continue with [the supervised connection-following trial](follow-connection.md#4-run-the-actual-experiment), and record remaining hardware limits in [the evidence ledger](evidence.md).
