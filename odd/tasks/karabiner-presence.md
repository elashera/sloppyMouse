# Karabiner-compatible presence observation
Implement the approved presence-only macOS follower observer without changing pairing or mouse-switch policy.
Branch: main; commit/push explicitly authorized on 2026-11-03; checks: compile/static review, no tests or hardware execution.

## Specs
- S1: "venga hazlo" authorizes the preceding proposal: observe the bound physical Keychron through IOKit service arrival/termination without opening the keyboard or receiving input values; ignore Karabiner's virtual keyboard.
- S2: Preserve exact local identity, existing two-second settling, ambiguity rejection, wake/session invalidation, positive authenticated destination evidence, and one-write/source revalidation guards. Disappearance alone must not authorize switching.
- S3: Keep input diagnostics separate and document that Karabiner coexistence and Bluetooth service lifecycle remain physically unverified until the user tests.

## Tasks
- T1 [S1,S2] inline: registry notifications/snapshot adapter and follow integration, regression sources; complete; compiler checks passed and original static blocker resolved.
- T2 [S3] inline: update behavior/help/evidence documentation; complete, physical acceptance explicitly pending.
- T3 [S1,S2,S3] independent static verifier after compiler checks; complete: successful-null-iterator blocker corrected and bounded recheck resolved; physical acceptance remains user-owned and pending. Risk items 2/4: permission/session guards and callback lifecycle.

## Log
- L1: "venga hazlo"
- L2: Clean baseline 4e45466. Read-only map found existing IOHIDManagerOpen/input callbacks in follower, while runtime decisions already use StablePresence. Preserve diagnostics, native session/Input Monitoring/secure-input gates, peer protocol and prewrite source revalidation. No device access, remote work or automatic switching during implementation.
- L3: Registry services must preserve DevSrvsID identity and secondary DeviceUsagePairs compatibility. Notifications invalidate continuity even on unchanged counts; bounded fresh snapshots reconcile current services before heartbeats. Registry failure is unknown/unavailable, never clean absence. A physical Bluetooth lifecycle test under Karabiner remains pending.
- L4: Earlier user instruction prohibits test execution; author regression cases and compile them only. No runtime RED claim. Task routed inline after delegated read-only mapping; no writer trigger. No branch/commit/push or installation in this change.

- L5: cargo check --locked --tests, cargo clippy --all-targets --locked -- -D warnings and cargo build --locked --release passed. No tests executed. RDD remains globally off. Static verifier against4e45466 identified successful IOService lookup with null iterator wrongly treated as unavailable; corrected to clean absence while nonzero status remains error, regression authored. Advisory retained: collapsed reconnect invalidates epoch but does not fabricate a new arrival/retry token.

- L6: Final cargo clippy --all-targets --locked -- -D warnings and cargo build --locked --release passed after correction. Scoped rustfmt and git diff --check passed. Independent static recheck resolved original blocker. No test suite, observer, native app, registry inventory, hardware, installer or remote access executed. Existing installed app is unchanged; scripts/build-macos-app.sh installs current source when user chooses. No commit/push.

- L7: User: "instala esta y pushea cambios". Release installer completed; /Applications/SloppyMouse.app installed without launch. Backup /Applications/.sloppymouse-install.3PyDpQ/Previous.app; log .local/karabiner-install.5cxCym/build.log. Staged/installed executable comparison and strict deep codesign passed. Cargo/package raw helper bytes differ due re-signing; comparison of signature-stripped temporary copies found only the signer-adjusted __LINKEDIT virtual allocation size changed, all other bytes identical. No tests/hardware executed. Origin main matched baseline4e45466 before commit. Commit/push of this feature authorized, unrelated work excluded.
