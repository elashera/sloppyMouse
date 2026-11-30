# Follow the Keychron connection

**Experimental, Mac ↔ Mac, Bluetooth only.** The Logitech follows the Mac where the bound Keychron connects, including reconnection. **No typing is required.** An ordinary keyboard connection must be stable for at least 500 ms; then the source sends at most one physical mouse-channel change and the destination verifies arrival. This is connection following, not shortcut interception or input forwarding.

**Update both Macs.** This version uses peer protocol 3 and rejects older follower versions. Existing configuration and pairing files stay unchanged. Connection-following success was user-reported after correcting permissions on 2026-10-26; independent and robustness acceptance remain pending. See [the evidence ledger](evidence.md). If the mouse and keyboard start on different Macs, enabling both updated agents may bring the mouse to the keyboard after settling.

Already configured? Use the [menu-bar app](menu-bar.md): use Connect on both Macs with the saved pair. Do not recreate existing keys or configuration just to update. The steps below cover initial setup and a supervised CLI trial; do not run a CLI agent alongside the app.

For app-managed pairing without transferring a key file, use [persistent code pairing](pairing.md). The manual key/agent-init steps below remain an advanced CLI alternative; do not recreate existing keys when updating.

## 1. Prepare both Macs

Build this version on each Mac:

```sh
cargo build --locked --release
BIN=./target/release/sloppymouse
mkdir -p .local
"$BIN" check-config --config .local/mac.json
```

If the binding does not exist, use steps 1–2 of [second-mac.md](second-mac.md). Each Mac needs its **own** device selectors; never copy `mac.json` between computers. The following commands use existing host IDs `mac-personal` (mouse channel 1) and `mac-secondary` (mouse channel 2). Check `check-config` output and substitute your actual host IDs if different. Group and logical keyboard/mouse IDs must agree, as must the queried physical mouse unit. Keyboard profile numbers need not match mouse channels and are not guessed by this setup.

Run in a logged-in console session with Input Monitoring access. Presence observation never reads keyboard input. Secure Input restricts destination eligibility, but no longer automatically prevents an awake source from releasing its mouse to a freshly verified destination. This is not complete screen-lock detection or a guarantee that HID access survives lock on every Mac. TCC denials and session changes remain non-authorizing; no permission or policy is bypassed. A sleeping/offline source cannot be expected to execute a switch. Keep manual controls available for supervised lock/sleep acceptance. Never disable the firewall; permit only the configured app/port/peer if local policy allows.

## 2. Pair explicitly once

On the first Mac only:

```sh
"$BIN" pair-key --output .local/pair.key
```

Transfer **that same binary file** to `.local/pair.key` on the second Mac using a secure method you control and are permitted to use (for example an encrypted removable drive). Do not generate a different key there, paste it into chat, print it, commit it, or send it through an untrusted channel. The application does not transfer files. On both Macs:

```sh
chmod 600 .local/pair.key
```

The key authenticates possession of the pairing secret, not a hardware certificate. Anyone holding it is a trusted peer; delete/replace the pair key on both hosts to revoke it. Files created here never overwrite existing files.

## 3. Configure addresses and channels

Find each Mac's LAN IP in its network settings. Replace `FIRST_MAC_IP` and `SECOND_MAC_IP` below with those numeric IPs. Use the same reachable LAN and the configured port; no discovery or remote login is needed.

**First Mac, mouse channel 1:**

```sh
"$BIN" agent-init \
  --binding .local/mac.json --key .local/pair.key \
  --peer-host mac-secondary --local-channel 1 --peer-channel 2 \
  --listen 0.0.0.0:24873 --peer SECOND_MAC_IP:24873 \
  --output .local/agent.json
```

**Second Mac, mouse channel 2:**

```sh
"$BIN" agent-init \
  --binding .local/mac.json --key .local/pair.key \
  --peer-host mac-personal --local-channel 2 --peer-channel 1 \
  --listen 0.0.0.0:24873 --peer FIRST_MAC_IP:24873 \
  --output .local/agent.json
```

Both agents have the same ownership logic. Lexical host-ID order only chooses which opens TCP; it does not make that machine the mouse controller. Traffic uses Noise NNpsk0 authenticated encryption. Only protocol/status metadata crosses the link, never keys, clicks or mouse motion. The pairing-key **file**, not its bytes, is referenced in the local config.

## 4. Run the actual experiment

Keep both original manual switches and a built-in trackpad available. For the first trial, put both peripherals on the **first Mac** initially. Start this command on **both Macs**, close together in time:

```sh
"$BIN" agent --config .local/agent.json --execute --seconds 3600
```

1. Wait for `peer_authenticated` and `baseline_ready` on both. `baseline_ready` identifies the verified mouse owner; it does not require typing. With both peripherals on the same Mac, no mouse change is needed.
2. Use the Keychron's original Bluetooth combination to select the second Mac. Do not type. Wait for its connection to settle (at least 500 ms for an ordinary switch, plus Bluetooth/coordination latency).
3. Expect `follow_requested` on the second Mac, `switch_attempt` on the first, and `mouse_arrival_confirmed` with `locally_verified: true` on the second. Verify the pointer actually works there.
4. Change the Keychron back to the first Mac without typing. Expect the reverse path and physical pointer operation.
5. Reconnect the Keychron to a Mac: that connection is also a valid destination. Activity from the built-in keyboard alone must not initiate a request.

Stop with Ctrl-C. Without `--execute`, the same flow is a dry-run: `dry_run` is reported and **the mouse must stay put**. Both peers must use the same execution mode. After a dry-run, restore both peripherals to one host and restart both agents for a clean real trial.

## If it does not follow

| Observation | Safe next action |
|---|---|
| Permission/session error | Check the supported macOS permission UI with your administrator if managed; do not bypass restrictions. Diagnostics alone do not prove the new permission gate passes. |
| `IOHIDManagerOpen failed (0xe00002c5)` | This belongs to the input diagnostic or an older follower. The current follower uses presence-only IOKit services and does not open the keyboard. The input diagnostic still requires releasing the keyboard in Karabiner; this is not a permission denial. |
| `peer_unavailable` | Check both agents, numeric addresses, port and authorized firewall rule. The owned session keeps making bounded connection attempts until Pause, Quit, or its deadline; these are not mouse-write retries. |
| Auth/configuration mismatch | Check the same key, group/logical IDs/unit, reciprocal host/channel mapping and matching dry-run/execute flags. |
| No `baseline_ready` | Check that exactly one Mac can verify control of the bound mouse. Missing/ambiguous observations do not authorize a switch. |
| `evidence_reset` or `reconnecting` | Wait for fresh observations or a new authenticated link. An idle interruption does not require putting both peripherals together. |
| `recovery_waiting` | A submitted transfer has no verified outcome yet. Wait for verified arrival; if neither Mac can establish it, use the mouse's original Easy-Switch control. The command is not blindly repeated. |
| `protocol_incompatible` | Update both Macs; saved pairing/configuration files remain valid. |
| `written` or `unknown`, no arrival | Do not resend blindly. Inspect both hosts and recover with the mouse's original Easy-Switch button. A write/disconnect is not arrival. |

Stale, ambiguous, or unavailable observations never authorize a switch. Transient transport loss is distinct from an uncertain physical write: reconnecting does not itself demand manual alignment. See the recovery model below. Timing limits are safety bounds, not measured performance promises.

## Record only evidence and timings

Keep results in `.local/`, without key contents, typed text, serials or raw device paths:

- Mac versions, transport, direction, physical pointer success, and whether input remained local.
- `presence_confirmation_age_ms`: age of the most recent settled-presence heartbeat when requesting. It is **not** connection-to-switch latency.
- `peer_exchange_ms` and `request_to_attempt_ms`: local-clock coordination observations.
- `reconnecting.reason`, `session_suspended.reason`, and `recovery_waiting.reason`: bounded cause labels; a transport interruption is not itself an uncertain mouse write.
- `control_probe_slow.elapsed_ms` and `fresh_readiness`: slow control-query diagnostics; unavailable or expired results remain non-authorizing.
- `prepare_and_write_ms`: source revalidation plus command call, **not** pure write latency.
- `request_to_arrival_ms` and `attempt_observed_to_arrival_ms`: destination-observed intervals, **not** synchronized cross-machine measurements or a pure Bluetooth reconnection latency.

Pure keyboard switch-detection and radio reconnection latency require external/manual markers and further hardware measurement. Do not claim these logs measure them directly. Arrival is request-correlated fresh control of the bound unit/channel, not proof that the request caused the physical change (a concurrent manual switch is observationally indistinguishable).

Remaining acceptance needs individually recorded results for both directions without typing, unchanged startup when co-located, split-startup reconciliation, reconnect without typing, sleep/wake, network loss, destination off and fast reversals. The user-reported success does not establish this full matrix. Tests involving sleep or lock require supervised physical acceptance; the code changes alone do not establish reliable locked-source control.

## Karabiner coexistence: presence-only keyboard observation

The macOS follower now watches the bound physical keyboard's IOKit service, without opening the keyboard or subscribing to input values. Karabiner may own keyboard events independently. This is an implementation change, **not yet a verified two-Mac compatibility claim**.

- Arrival/termination notifications invalidate continuity; bounded fresh registry snapshots reconcile current services before settled-presence heartbeats. A failed or malformed snapshot is unavailable, never clean absence. A successful empty lookup is clean absence.
- Existing local selectors remain valid: serial/path checks, Bluetooth transport, keyboard usage (including secondary usage pairs), and one matching physical service. Karabiner's virtual keyboard is not a substitute.
- The 500 ms settling period (2 s after a sleep/clock discontinuity or ambiguous match), sleep/clock discontinuity checks, Input Monitoring and console-session gates, separate secure-input destination eligibility, authenticated positive destination evidence and prewrite source revalidation remain. Registry observation does not remove all app permission requirements or certify screen-lock detection.
- A disconnect/reconnect collapsed between snapshots invalidates continuity but does not invent a new arrival token. An already-consumed connection is not retried without an observed absence and new arrival.
- No pairing, credentials, mouse-control protocol or automatic-start behavior changes. The separate `observe` input diagnostic still uses IOHIDManager and may conflict with Karabiner's exclusive access; it is not a prerequisite for following.

### Manual acceptance still required

With manual recovery available, verify that the actual physical keyboard service disappears on the source and appears on the destination when switching Bluetooth profiles, with Karabiner's modifications enabled. Check both directions, Karabiner restart, wake/reconnect and quick reversals. Confirm normal remapping and no movement from unrelated/virtual keyboards. A Bluetooth pairing record or persistent virtual service is not proof of a live connection. If the physical service stays published while disconnected, stop following: the presence-only assumption is not validated for that device/OS. Do not weaken identity or freshness guards to work around it.

## Automatic recovery and control-query performance

Protocol 3 distinguishes temporary transport/observation loss from a submitted
mouse write whose arrival is unknown. Pairing credentials are unchanged.

- Idle interruption: retain runtime transfer history, authenticate a fresh link,
  acquire fresh device evidence, and reconcile split peripherals automatically.
- Canceled before write: a typed canceled lease or a command never admitted to the
  control worker may coordinate a new request with fresh evidence. This is not a
  retry of a physical write; permanent refusal and dry-run remain distinct.
- Uncertain write: preserve the transfer hold across reconnects, never blindly
  repeat the command, and resolve it from fresh physical arrival evidence.
- Awake source with Secure Input active: permit source-only control when OS access,
  source absence and authenticated positive destination checks succeed. No key
  input is observed and no security setting is disabled.
- Missing permissions, unavailable session, or sleeping/offline source: wait or
  report the specific unavailable state, without treating it as keyboard absence.
- Pause and Quit end the owned session. The app does not restart a crashed helper.
  Managed sessions use an owner pipe and have no 12-hour deadline. Before queuing a
  physical write, the source publishes the exact transfer ID in its private pair
  directory. Restarting either or both saved sessions restores that hold until
  fresh destination arrival or a definite prewrite cancellation resolves it.
  The bounded manual CLI retains only process-local history.

Control readiness no longer needs the full diagnostic name/capability query on
every cycle. The connection-scoped control cache resolves feature indices once,
then freshly checks physical unit, device type and channel. Errors invalidate the
cache. A write consumes its preparation and connection before the single attempt.
The public diagnostic `probe` remains unchanged. Slow HID work must not stall the
coordination heartbeat, and stale probe results must never authorize a write.

During a split or pending transfer the coordinator uses a 40 ms loop delay. Idle
coordination uses 100 ms. It schedules switches ahead of new background probes.
The 500 ms ordinary keyboard settle, wake quarantine and final HID checks still apply.

Cause and timing metadata contain bounded labels/durations, not keyboard contents
or raw paths. They support later before/after measurements; no measured latency or
physical lock/sleep reliability improvement is claimed by this implementation.
