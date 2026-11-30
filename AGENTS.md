# Working on sloppyMouse

Build a local, open-source tool in which the physical Logitech mouse follows the computer selected by the Keychron keyboard. This file is for development; hardware procedures belong in [docs/second-mac.md](docs/second-mac.md).

## Scope and current state

- Phase 1 provides Rust CLI diagnostics, local device binding, native keyboard observation and explicit manual mouse switching.
- Experimental macOS connection-following (no typing, protocol 3) and authenticated peer coordination are implemented. Protocol 3 automatic recovery has hardware-free tests. Source-only control and recovery still require supervised trials; physical acceptance remains pending. Earlier protocol 2 connection-following success after correcting permissions was user-reported on 2026-10-26. One supervised two-Mac trial of the earlier typing-based mode passed in both directions (2026-10-23); robustness acceptance (sleep/wake, reconnect, network loss, fast reversals) is still pending. See `docs/follow-connection.md` and `docs/evidence.md`.
- The immediate hardware target is Mac ↔ Mac over already-paired Bluetooth profiles. Windows code exists but has only been cross-checked, not run on Windows.
- The user observed one successful mouse channel 1 → 2 switch from the first Mac. Manual return to 1 was independently probed. The user also reports a successful software return 2 → 1. The second-Mac observer works when Karabiner-Elements does not seize the Keychron (`0xe00002c5` is exclusive access, not a permission denial).
- Check [docs/evidence.md](docs/evidence.md) before asserting compatibility. Unit tests, compilation, command writes and destination arrival are different evidence.

## Non-negotiable boundaries

- No Logitech software/services, firmware changes, accounts, cloud, telemetry or network KVM.
- Never intercept and forward keyboard contents, pointer movement or clicks. Observe device-specific activity without recording key values or consuming local input.
- No clipboard, file sharing, screen-edge switching, auto-start installer or remote-control feature in this scope.
- Preserve the original physical switching and pairing mechanisms. Never re-pair devices as a side effect of a diagnostic.
- Run in an ordinary logged-in user session. Do not bypass TCC, secure desktops, corporate policies or firewalls.
- A future switch request must originate from a positive destination signal, never keyboard disappearance alone. The user explicitly wants connection/reconnection following, not proof of profile intent. Stable native presence and fresh authenticated peer evidence may select the destination, including initial split peripherals; raw enumeration alone must not write.

The native macOS menu-bar wrapper in `macos/` is now in scope. It opens disabled by default. A per-pair Reconnect at Login opt-in can restore following. It controls only its owned child, and does not alter the Rust protocol. Windows UI remains deferred.

## Code map

| Module | Responsibility |
|---|---|
| `src/main.rs` | CLI arguments and command orchestration; dry-run versus execution |
| `src/bootstrap.rs` | New local Bluetooth bindings from explicit enumerated paths; no overwrite |
| `src/config.rs`, `src/inventory.rs` | Logical identities, OS-local selectors, transport and destination validation |
| `src/hidpp.rs` | Report framing/correlation, injectable `ReportIo`, bounded queries, single-write switching |
| `src/logitech.rs` | Dynamic HID++ discovery, physical unit/type/channel guards |
| `src/keyboard/` | Native macOS IOHID and Windows Raw Input observers plus conservative signal gate |
| `src/follow.rs`, `src/peer.rs`, `src/agent*.rs` | Pure coordination, bounded authenticated transport, explicit pairing and experimental runtime |
| `tests/` | Hardware-free protocol, configuration, guard, observer and public CLI tests |
| `docs/research.md` | Primary-source protocol/API/licensing notes |

Keep native adapters separate from shared policy. Preserve `ReportIo` injection for deterministic tests. Do not add a dependency where the existing API suffices; explain any dependency/licensing tradeoff.

## Device and protocol rules

- Never identify a physical unit solely by its commercial name or VID/PID. Require a specific local selector and exactly one match; check the mouse's queried unit ID before switching.
- OS paths can change. Do not copy another computer's binding file or assume serial/path formats match across systems.
- Bluetooth and receivers are different control paths. Do not assume receiver compatibility from Bluetooth success.
- Resolve ChangeHost `0x1814` dynamically. Never hardcode the observed feature index or paste an unexplained packet.
- Public mouse channels are 1-based; protocol host indices are 0-based. Convert once at the transport boundary.
- Keyboard profiles and mouse channels are independent. Do not invent a keyboard profile to run a mouse-only test.
- A switch is at most one write. Disconnect before acknowledgement means an uncertain outcome, not permission to retry. Arrival must be checked on the destination.
- macOS must remain non-seizing. Windows activity observation reads `RID_HEADER`, not key payloads; preserve normal local input delivery.
- All current keyboard events remain `automatic_switch_eligible: false`. These diagnostic events remain non-authorizing. The connection-follow coordinator uses separate settled-presence signals; hardware acceptance must be recorded separately.

## Development and checks

Use Rust/Cargo (validated locally with 1.93.1) and the native platform toolchain. Keep `Cargo.lock` committed.

```sh
cargo test --locked
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo build --locked --release
```

If the Windows standard-library target is installed, check the adapter without pretending it is a runtime test:

```sh
cargo clippy --all-targets --locked --target x86_64-pc-windows-gnu -- -D warnings
```

For behavior changes, reproduce the failure or add a failing deterministic test first, then implement and verify. Cover the public CLI's exit status, output and unchanged files on rejection. Keep tests and help/docs with the behavior. Never run `switch* --execute` as part of an automated test or routine build.

## Repository hygiene and delivery

- Inspect `git status` first. Preserve unrelated edits; do not reset, clean or overwrite local work.
- Keep bindings, serials, OS paths, raw captures and hardware logs in gitignored `.local/`. `.atl/` is local tooling, not product source. A private GitHub repository is not a reason to commit secrets or unique device identifiers.
- Keep code, comments and documentation in English unless explicitly requested otherwise.
- Use Conventional Commits; never add AI attribution or `Co-Authored-By` lines.
- Update the evidence ledger when a real test changes the known compatibility boundary, stating whether it was independently observed or user-reported.
- Do not access another computer, discover/reuse remote sessions or publish changes without explicit authorization for that destination, operation and authentication method.
- The user explicitly authorized experimental Phase 2 implementation before second-Mac keyboard validation. Preserve that evidence boundary; do not treat implementation as physical acceptance. Diagnose permission failures without assuming corporate policy is the cause. No fixed master host.
- Run `agent` only with explicit user authorization and manual recovery available. Never run `agent --execute` in automated tests. Native diagnostic events remain non-authorizing; settled-presence follower signals require the coordinator and source revalidation.
