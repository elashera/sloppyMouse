# sloppyMouse — Phase 1

Local, open-source diagnostics for **mouse follows keyboard**. This is not yet an automatic follower and is not a network KVM. The mouse and keyboard continue sending input directly to the selected computer. No Logitech software, firmware modifications, networking, accounts, telemetry, GUI, or input injection.

**Hardware progress:** a software mouse switch from the first Mac/channel 1 to the second Mac/channel 2 was user-confirmed; a read-only probe verified manual return to channel 1. The Keychron activity/negative-control test on the first Mac was also user-reported successful. **Still pending:** the second Mac's observation and software return path, automated arrival confirmation, false-event scenarios and Windows runtime. See [the evidence ledger](docs/evidence.md).

## Start on the second Mac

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
- CLI: bounded foreground diagnostics. No daemon registration, autostart, privileged service or remote port.
- Peer transport and the coordination state machine are intentionally deferred to Phase 2. They must keep keyboard and mouse ownership separate and authenticate all requests.

Observed activity means **input from this device**, not intentional profile switching. Initial discovery, arrival, disappearance, wake and reconnection never authorize a switch. Every event says `automatic_switch_eligible: false`. Two-second quarantine and one-event-per-second coalescing are conservative diagnostic policies, **not a claimed switch-detection latency**. If physical testing supports only activity, the eventual mode must be named “follow when typing” / “seguir al empezar a escribir”.

[Protocol, dependencies and licenses](docs/research.md) · [Hardware test steps](docs/hardware-tests.md) · [Verified vs pending](docs/evidence.md)
