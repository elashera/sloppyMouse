# sloppyMouse

Local hardware switching: the Logitech mouse follows the Mac where the Keychron connects, without typing, Logitech software or input forwarding. **Experimental Mac ↔ Mac connection-following is implemented.** Earlier protocol 2 following was user-reported working; the new protocol 3 recovery/control path has hardware-free recovery tests, with physical acceptance pending. Both Macs must run peer protocol 3; older follower versions are incompatible. Existing pairing/configuration files are unchanged.

## Start here

- **Already configured:** use the [macOS menu-bar app](docs/menu-bar.md), and choose Connect on both Macs. Enable **Connection Options → Reconnect at Login** on each for automatic restoration.
- **First setup:** open the app's [first-run assistant](docs/menu-bar.md#first-run-setup), select your devices, then use [persistent code pairing](docs/pairing.md). No JSON files, terminal commands or key transfer are required. [Manual CLI setup](docs/follow-connection.md) remains available. The new pairing implementation still needs executed validation.
- **Troubleshooting or contributing:** see the [documentation index](docs/README.md), [verified/pending evidence](docs/evidence.md) and [contributor instructions](AGENTS.md).

The macOS follower now uses presence-only IOKit keyboard observation to avoid competing with Karabiner for input. [Karabiner coexistence acceptance](docs/follow-connection.md#karabiner-coexistence-presence-only-keyboard-observation) remains pending; the input diagnostic still requires non-exclusive access.

No Windows GUI, cloud, telemetry, firmware changes or network KVM.

## Developer CLI setup on the second Mac

App users repeat the assistant on the other Mac. The following is an optional developer workflow, not an app prerequisite.

Follow **[docs/second-mac.md](docs/second-mac.md)**. It contains fresh-checkout commands, local binding, keyboard checks, and the exact channel **2 → 1** return test. No existing `.local/` configuration is shipped or required.

```sh
gh repo clone elashera/sloppyMouse
cd sloppyMouse
cargo build --locked --release
./target/release/sloppymouse enumerate
```

Use `bind-bluetooth` with explicitly selected paths from this computer to create a new local config. Keep private device identifiers in gitignored `.local/`; never copy another Mac's identifiers. Contributor/coding-agent instructions live in **[AGENTS.md](AGENTS.md)**, separately from the hardware runbook.

## Commands

| Command | Effect |
|---|---|
| `setup-ui --store DIRECTORY` | App helper for device discovery and a new private local binding; diagnostic queries only, no switching. |
| `pair-ui --store DIRECTORY` | App helper for one explicit code-pairing/profile operation via private stdin; no hardware switching. |
| `pair-key --output FILE` | Creates a random private pairing key, never prints or overwrites it. |
| `agent-init --help` | Explicit local bindings, peer addresses and independent mouse-channel mapping. No hardware/network action. |
| `agent --config FILE [--execute] [--seconds 3600]` | Experimental authenticated follow-on-connection on macOS. Default dry-run; both peers must agree. |
| `enumerate [--all]` | Lists currently enumerated HID interfaces and OS-local identities. No hardware writes. Several usage collections can share a physical device/path. |
| `probe --path PATH [--device-index 255] [--report-id 17]` | Sends only read/query HID++ requests, checking protocol, device name/type/unit ID, advertised transports and dynamic ChangeHost capabilities. |
| `bind-bluetooth --keyboard-path PATH --mouse-path PATH --host NAME --output FILE` | Read-only Bluetooth discovery and a NEW local binding; refuses overwrite and does not guess keyboard profiles. |
| `switch-channel --config FILE --from 2 --channel 1 [--execute]` | Explicit mouse-only diagnostic with a live source-channel/identity guard; dry-run unless `--execute`. |
| `check-config --config FILE` | Validates explicit local bindings; no hardware access. |
| `observe --config FILE --seconds 30` | Bounded native keyboard diagnostics, no automatic activation or switching. |
| `switch --config FILE --to HOST` | Validates identity, target and capabilities; dry-run by default. |
| `switch --config FILE --to HOST --execute` | Sends **one** switch command from the host that currently controls the bound mouse. No automatic retry or arrival claim. |
| `watch-mouse --config FILE [--channel 1] --seconds 30` | Destination-side verification of matching mouse control and configured channel after initial unavailability. Not a network acknowledgement or proof of a request's causality. |

`probe` needs a path from the current enumeration. macOS registry paths may change after reconnection. A serial-based selector is useful only after confirming that it identifies this unit locally. With no trustworthy serial, use an exact `path`; an obsolete path fails closed. VID/PID alone is refused, as is an ambiguous match. Each OS keeps its own binding file; shared logical IDs do not imply shared OS identifiers.

`switch --execute` and `switch-channel --execute` can immediately remove the mouse from this host. Keep the built-in trackpad or another pointer available. Use only an already-paired, explicitly verified destination channel. Recover with the original physical Easy-Switch button; no pairing or firmware settings are changed by this project.

## Build and check

```sh
cargo test --locked
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
```

On Windows, use a native Rust toolchain and `cargo build --locked`, then `target\debug\sloppymouse.exe`. The Windows backend is implemented and cross-checked, but a build/check on macOS is **not** a Windows runtime test.

## Design boundaries

- `config` / `inventory`: local selectors, logical association, explicit destinations, separate keyboard profiles and mouse channels.
- `hidpp` / `logitech`: shared protocol with an injectable report transport, live identity/capability verification and single-attempt switching.
- `keyboard`: shared conservative event gate; IOHID callbacks on macOS, Raw Input **headers only** on Windows.
- `follow`: conservative pure coordinator; positive settled destination presence, separate mouse/keyboard state, bounded transition, consumed requests and independent arrival.
- `peer`: pair-secret authenticated/encrypted bounded TCP; explicit endpoint and no discovery.
- `agent` / `agent_config`: user-session runtime, private pairing, fresh source guards and manual recovery. No daemon registration, autostart installer or privileged service.

Every diagnostic `observe` event remains `automatic_switch_eligible: false`; neither raw enumeration nor keyboard disappearance alone authorizes a switch. The agent uses separate settled-presence signals, fresh authenticated peer evidence and source revalidation. Connection/reconnection intentionally counts, including initial split peripherals, without inferring profile intent or requiring typing. An ordinary connection must remain stable for 500 ms (2 s after a clock discontinuity or ambiguous match). This is **not an end-to-end latency guarantee**.

[Protocol, dependencies and licenses](docs/research.md) · [Hardware test steps](docs/hardware-tests.md) · [Verified vs pending](docs/evidence.md)
