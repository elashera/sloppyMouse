# Try the mouse following the Keychron

**Experimental, Mac ↔ Mac, Bluetooth only.** Change the Keychron's native profile, wait two seconds, then type on the destination. The source agent sends one physical mouse channel change; the destination probes the mouse before confirming arrival. This is **follow when typing**, not immediate shortcut detection or input forwarding. One supervised two-Mac trial has passed in both directions (see [evidence.md](evidence.md)); robustness scenarios remain untested.

## 1. Prepare both Macs

Build this version on each Mac:

```sh
cargo build --locked --release
BIN=./target/release/sloppymouse
mkdir -p .local
"$BIN" check-config --config .local/mac.json
```

If the binding does not exist, use steps 1–2 of [second-mac.md](second-mac.md). Each Mac needs its **own** device selectors; never copy `mac.json` between computers. The following commands use existing host IDs `mac-personal` (mouse channel 1) and `mac-secondary` (mouse channel 2). Check `check-config` output and substitute your actual host IDs if different. Group and logical keyboard/mouse IDs must agree, as must the queried physical mouse unit. Keyboard profile numbers need not match mouse channels and are not guessed by this setup.

Use only an unlocked, interactive user session. The observer checks Input Monitoring access, secure input and console-session state. If denied, it exits without switching. A company policy may prevent permission being granted; this software does not bypass it. Complete screen-lock detection is **not verified**: stop both agents before locking, changing user session or sleeping during this experiment. Never disable the firewall; permit only the configured app/port/peer if local policy allows.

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

Keep both original manual switches and a built-in trackpad available. Put both peripherals on the **first Mac** initially. Start this command on **both Macs**, close together in time:

```sh
"$BIN" agent --config .local/agent.json --execute --seconds 3600
```

1. Wait for `peer_authenticated` on both. Wait three seconds, then type a little with the Keychron on the first Mac until **both logs show `baseline_ready`**. No mouse change should occur.
2. Use the Keychron's original Bluetooth combination to select the second Mac. Wait two seconds, then type a few characters into a harmless local text field there. Keep typing briefly until the request is observed; early quarantined input still reaches the local application but cannot trigger the agent.
3. Expect `follow_requested` on the second Mac, `switch_attempt` on the first, and `mouse_arrival_confirmed` with `locally_verified: true` on the second. Verify the pointer actually works there.
4. Change the Keychron back to the first Mac, wait two seconds, then type there. Expect the reverse path and physical pointer operation.
5. Type using the built-in laptop keyboard: it must not initiate a request. Do not save the typed content in test records.

Stop with Ctrl-C. Without `--execute`, the same flow is a dry-run: `dry_run` is reported and **the mouse must stay put**. Both peers must use the same execution mode. After a dry-run, restore both peripherals to one host and restart both agents for a clean real trial.

## If it does not follow

| Observation | Safe next action |
|---|---|
| Permission/session error | Check the supported macOS permission UI with your administrator if managed; do not bypass restrictions. Diagnostics alone do not prove the new permission gate passes. |
| `IOHIDManagerOpen failed (0xe00002c5)` | Another process has seized the keyboard (for example Karabiner-Elements with "Modify events" enabled for it). Release it there; this is not a permission denial. |
| `peer_unavailable` | Check both agents, numeric addresses, port and authorized firewall rule. Startup allows at most eight connection attempts, not mouse retries. |
| Auth/configuration mismatch | Check the same key, group/logical IDs/unit, reciprocal host/channel mapping and matching dry-run/execute flags. |
| No `baseline_ready` | Put both peripherals on one Mac, wait three seconds and type there. The other Mac must report the bound keyboard absent. Missing/ambiguous observations are not activation. |
| `evidence_reset`, timeout, link/observer failure | Restore both peripherals manually, stop/restart both agents, establish baseline again. No pending switch is resumed across reconnect. |
| `written` or `unknown`, no arrival | Do not resend blindly. Inspect both hosts and recover with the mouse's original Easy-Switch button. A write/disconnect is not arrival. |

A slow probe (>1s), slow peer exchange (>1s), process gap/clock divergence, duplicate device identity or overflow fails closed. These are conservative safety cutoffs, not measured performance promises. On active connection loss the process exits; recovery is explicit rather than unattended reconnect. This limitation is intentional for this experimental version.

## Record only evidence and timings

Keep results in `.local/`, without key contents, typed text, serials or raw device paths:

- Mac versions, transport, direction, physical pointer success, and whether input remained local.
- `activity_to_request_ms`: accepted observer event to request. It does **not** measure the time from the native profile shortcut.
- `peer_exchange_ms` and `request_to_attempt_ms`: local-clock coordination observations.
- `prepare_and_write_ms`: source revalidation plus command call, **not** pure write latency.
- `request_to_arrival_ms` and `attempt_observed_to_arrival_ms`: destination-observed intervals, **not** synchronized cross-machine measurements or a pure Bluetooth reconnection latency.

Pure keyboard switch-detection and radio reconnection latency require external/manual markers and further hardware measurement. Do not claim these logs measure them directly. Arrival is request-correlated fresh control of the bound unit/channel, not proof that the request caused the physical change (a concurrent manual switch is observationally indistinguishable).

Next tests after both directions succeed: no movement on startup/restart, reconnect without typing, sleep/wake, network loss, destination off and fast reversals. These remain hardware acceptance work, not passed tests.
