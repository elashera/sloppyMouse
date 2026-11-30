# Hardware and implementation evidence ledger

## Current status — 2026-11-30

| Area | Evidence boundary |
|---|---|
| Protocol 2 connection-following, no typing | User-reported working after correcting permissions. Not independently traced; direction coverage and timing were not specified. |
| Earlier typing-based mode | One supervised two-Mac trial passed in both directions on 2026-10-23. This is historical protocol 1 evidence, not protocol 2 acceptance. |
| Karabiner / presence-only follower | IOKit arrival/termination notifications and fresh physical-service snapshots replace keyboard opening/input callbacks. Compiler/static verification recorded below; no Karabiner, registry lifecycle or two-Mac hardware trial executed. |
| Protocol 3 recovery | Both menus stuck waiting for fresh evidence was user-reported. Hardware-free tests reproduced lost requests during observer recovery and verify same-ID resumption, source write holds across restart, changed peer addresses and persistent Pause. The user’s exact physical failure, login-item execution, sleep/wake and end-to-end latency remain unverified. |
| Robustness | Sleep/wake, network loss, fast reversals and the complete connection-following acceptance matrix remain pending. |
| Other platforms/transports | No Windows runtime or receiver/Bolt acceptance. |
| Persistent native code pairing | Native production build and local installation passed; the user supplied a screenshot of the pairing window after its constraint-order fix. Automated execution and two-Mac acceptance pending. Existing user-reported following success does not validate this new flow. |
| First-run device assistant | Rust checks including test compilation and native Swift production/app packaging passed. Regression tests are authored but not executed by user instruction. Independent static review found managed-locator and label-bound defects; one correction batch and bounded static recheck resolved both. Swift test sources also compile with explicit testing support, without test execution. No setup UI, hardware discovery/binding or two-Mac trial executed. |
| Software checks | Dated results below belong to their respective versions. The 2026-10-26 repository review was static; it did not rerun suites or operate hardware. |

For current use, start with [the menu-bar app](menu-bar.md) or [connection-following setup](follow-connection.md). The sections below retain the original observations and their historical limitations; they are not all statements of today's state.

### User report after permission correction — 2026-10-26

After the local app was rebuilt/reinstalled and the user updated the other Mac, the user reported: **“vale funciona, era tema permisos”**. Record this as user-reported connection-following success and a user-reported permission diagnosis. No independent trace establishes the precise permission attribution, both transfer directions, reconnection behavior or broader robustness.

The local reinstall verified the bundle signature and that installed executables matched the freshly built bundle. It did not activate following, change OS permissions or independently test physical arrival. Stable release signing remains deferred.

## Initial diagnostic environment — 2026-10-22

**Date:** 2026-10-22. **System actually used:** macOS 26.6.2 (25G83), arm64, Rust/cargo 1.93.1. No Windows host or second Mac was accessed. No SSH session, remote execution or transfer to the second Mac was used for hardware diagnostics. GitHub publication was separately authorized and is recorded below.

## Initial hardware observations — 2026-10-22

| Check | Observed result | Boundary |
|---|---|---|
| Native `hidutil` + IORegistry enumeration | MX Master 3S `046d:b034`; Keychron V1 Ultra 8K `3434:0c11`; both Bluetooth Low Energy. | Confirms OS-advertised model/identifiers and current transport, not retail SKU or receiver compatibility. |
| Rust CLI enumeration | Both physical devices and their multiple usage collections identified; device-local serial/path retained only in gitignored files. | Enumeration is not profile activation or delivered input. |
| Read-only mouse `probe` | HID++ **4.5**, mouse kind **3**, OS serial matches queried unit ID, ChangeHost **0x1814 → index 10**, **3** hosts, current channel **1**, advertised BLE model **B034**. | Successful capability/identity queries only; no ChangeHost mutation sent. |
| Probe duration | Initial debug probe **314 ms**. | This is a multi-query capability probe, **not switch, keyboard-detection or reconnection latency**. |
| Native keyboard observer | Runs non-exclusively; 8-second and 30-second runs each reported one `baseline_present` for the bound Keychron, with no eligible automatic switch. | No physical typing, native profile transition or built-in keyboard exclusion was exercised. No `activity` event was observed. Silence is not proof of input permission. |
| Logitech process-name check | No matching running Options/Logitech process found at inspection time. | Not a comprehensive installation audit. The code neither installs nor depends on Logitech software. |

## Subsequent user-assisted hardware tests

- The user confirmed the Keychron activity test, normal local typing and integrated-keyboard negative control behaved as instructed. This is **user-reported**, not an independently retained activity trace. The earlier baseline-only runs above remain baseline-only evidence.
- The user confirmed both hosts are Macs and mouse channels are first Mac **1**, second Mac **2**. Keyboard profile numbers remain unknown.
- One isolated local runner reused the guarded Rust library to query the correct mouse, dynamically resolve ChangeHost and send exactly one **1 → 2** command. The user confirmed the mouse worked on the second Mac and manually returned it to 1. A subsequent read-only probe independently confirmed the bound mouse back on channel 1.
- The write call took **14 ms**, not end-to-end switching latency. Arrival at the second Mac was user-observed, not an independent destination-agent acknowledgement. No retry was sent.
- The private runner did not become a hidden setup dependency: the supported `switch-channel` command now exposes the same source/target diagnostic without requiring an invented keyboard profile. Its physical mutation is not automatically retested by builds.

## Phase 1 automated/code checks — historical

- `cargo test --locked`: **19 tests passed** (1 backend unit test, 5 CLI/file tests, 5 control/selection tests, 3 keyboard-gate tests, 2 onboarding tests, 3 protocol tests).
- `cargo fmt --all -- --check`: passed.
- `cargo clippy --all-targets --locked -- -D warnings`: passed.
- `cargo clippy --all-targets --locked --target x86_64-pc-windows-gnu -- -D warnings`: passed. This checks Windows code/types; **no Windows executable was linked or run**.
- `cargo build --locked --release`: passed on this Mac; the release binary repeated the physical read-only capability probe successfully.
- Release `switch` dry-run with an explicitly synthetic channel-2 destination: `dry_run_no_switch`, arrival false. This exercises planning only, not a verified host mapping. The real config still has no destinations; an unconfigured Windows target is correctly rejected before hardware access.
- Protocol test-first observation: two assertion failures before implementation, then three passing tests.
- Keyboard gate test-first observation: baseline/wake suppression failed before implementation, then passed. A separate test's schema field-count typo was corrected from seven to six; that was a test error, not a production behavior fix.
- Additional fake-transport and CLI regression tests check dynamic indices, stale reply rejection, single-attempt switching, identity/type/channel guards, distinct keyboard/mouse profile numbers, integrated/other-device exclusion, and rejection without configuration mutation. They are **not physical tests**.
- The absent Clippy component and the Windows GNU Rust standard-library target were installed for local checks. No daemon, autostart entry, driver, permission setting or Logitech tool was installed.

## Phase 1 second-Mac handoff checks — historical

- `bind-bluetooth` created a fresh local configuration from currently enumerated device paths and live mouse capabilities; `destinations` remained empty. The new file was mode `0600`; the original local config hash was unchanged.
- Release `switch-channel --from 1 --channel 2` returned a read-only plan with dynamic feature index 10 and no arrival claim. The wrong expected source (`--from 2`) was rejected. **No mutating switch was sent during this handoff check.**
- `watch-mouse --channel 1` rejected the already-connected mouse as a baseline, not a new arrival.
- Four new behaviors had observed runtime RED before implementation (two CLI assertions and two domain tests), then passed. An initial test-fixture compile error and a Clippy `useless_vec` warning were corrected; neither was a hardware failure. Additional file-creation/ambiguity regressions passed.
- Formatting, native Clippy, Windows cross-target Clippy and native release build passed. Second-Mac runtime remains pending; use [its runbook](second-mac.md).

## Phase 1 review and repository delivery — historical

Initial implementation and checks ran inline, as explicitly requested. The subsequent second-Mac handoff received independent read-only verification in a fresh scratch copy: 19 repository tests, formatting and native Clippy passed; additional scratch guard/file-creation probes and public CLI/help checks passed. No reproducible code blocker was found. This verification did not use real hardware or remote access and is not native-review approval. The early untracked native assessment could not classify the candidate. After explicit product-only staging, native assessment returned `risk: medium`, `review_due: false`, `review_due_reason: under_budget`. No native START, candidate consent, receipt or approval occurred. Independent verification is not a native-review receipt. The user explicitly authorized private GitHub publication through the existing gh session. GitHub returned owner `elashera`, `private: true`, default branch `main`; the initial remote commit matched local `6daf6c93addbb8f7217815a9d34c7d02e0e6501a`.

At that delivery, the local work branch was `feat/phase1-diagnostics`; the published default branch was `main` in the private [elashera/sloppyMouse](https://github.com/elashera/sloppyMouse) repository. The pre-existing `.atl/` files and private `.local/` bindings are preserved and excluded from Git. No pull request, installer, deployment or second-Mac remote operation was performed. The user explicitly accepted this complete initial repository delivery without a PR.

## First integrated two-Mac trial (2026-10-23)

Both agents ran with `--execute` under user supervision, Karabiner-Elements not seizing the Keychron. Retained second-Mac log: `.local/agent-run.log` (not committed).

| Step | Second-Mac observation |
|---|---|
| Startup | `peer_authenticated`, then `baseline_ready` with owner `mac-personal`; no mouse movement. |
| Keychron to second Mac, typing | `follow_requested` (`activity_to_request_ms` 276, `peer_exchange_ms` 190); `source_attempt_observed` (`request_to_attempt_ms` 674); `mouse_arrival_confirmed` with `locally_verified: true` (`request_to_arrival_ms` 1946). User confirmed physical pointer operation. |
| Keychron back to first Mac, typing | Local `switch_attempt` `outcome: written`, `automatic_retry: false`, `prepare_and_write_ms` 209; peer-reported `mouse_arrival_confirmed` for `mac-personal`. User confirmed physical pointer operation on the first Mac. |
| Whole run | Exactly one request per direction; no spurious `follow_requested`. |

Both directions of follow-when-typing are therefore observed end to end on real hardware: the second-Mac agent log is independent evidence, while first-Mac logs and pointer operation are user-reported. Timings come from unsynchronized local clocks and exclude the keyboard's own profile-switch time; they are single observations, not latency guarantees. The user reported "everything works"; an explicit built-in-keyboard negative control during this run is not separately evidenced. Sleep/wake, reconnect without typing, network loss and fast reversals remain untested.

## Remaining evidence gaps

- The mutating `switch --execute` command on real hardware and receiver/Bolt transport.
- Independent destination-agent arrival evidence for the first Mac: the second-Mac arrival is now locally verified in a retained log (see the integrated trial above), but first-Mac arrival is peer-reported only.
- Independently retained first-Mac Keychron activity/negative-control traces and protocol 2 settled-connection traces on both Macs. Second-Mac post-quarantine activity was observed in the historical diagnostic report; it does not establish the full connection-following matrix.
- Suspension/resumption, screen lock/secure desktop, agent restarts, ambiguous serials, duplicate devices, rapid direction changes and corporate access restrictions.
- Any Windows runtime behavior, permissions, Bluetooth collection selection or Raw Input/hidapi identity correspondence.
- Keyboard detection, coordination and mouse reconnection latency. No latency target is promised.
- Connection-following robustness and stress scenarios. Both directions passed one supervised typing-based trial; protocol 2 success is user-reported, not a fully recorded acceptance matrix.

## Next supervised acceptance

The detailed second-Mac configuration, callback trace, code changes, checks and the resolved Karabiner-Elements exclusive-access blocker (`0xe00002c5`) are recorded in [the Keychron diagnostic report](second-mac-keychron-diagnostic.md). Post-quarantine Keychron `activity` was independently observed on the second Mac.

Follow [the current integrated trial](follow-connection.md#4-run-the-actual-experiment): verify permissions on both Macs, establish baseline with both peripherals on Mac 1, change the Keychron to Mac 2 **without typing**, then record physical mouse arrival and repeat the reverse direction. Do this only under explicit user supervision, not as an automated repository check.

Raw local evidence lives under `.local/` and is intentionally not committed. Public evidence here omits unique serials and OS paths.

## Experimental Phase 2 implementation (2026-10-22)

At implementation time, the user requested integration before further hardware tests. Reverse mouse 2 → 1 success was user-reported; second-Mac keyboard activity had not yet been tested. Corporate-policy interference is a hypothesis, not a diagnosis. No policies or permissions were changed.

Added typed native activity with health epochs, fresh timestamps/quarantine and overflow rejection; Noise pair-secret transport; strict group/device/channel agreement; pure symmetric coordination; private key/config CLI; one-write runtime with source revalidation and destination control confirmation. Tests use pure samples, fake mouse adapters and localhost sockets only. No physical agent or automatic hardware switch has been run during implementation. Full lock behavior, receivers and Windows follower runtime are unsupported/unverified.

Implementation verification results are recorded in the Phase 2 task log. Prior Phase 1 counts above are historical, not the current suite count.

### Phase 2 software verification and delivery

- Final local full suite: **56 tests passed**. Independent fresh-scratch checks passed native formatting/Clippy, Windows cross-target Clippy and release build. Windows execution remains untested.
- Independent review found a continued-typing liveness race; the retained regression failed before the fix and passed afterward. A separate bounded recheck passed the six follow tests plus baseline/future-activity rejection. Existing public diagnostic command outputs matched the previous commit in the verifier comparisons.
- Implementation commit: `62a5f08b35fdfa90eb13018cdf870b6171d845e4`. The user explicitly requested commit/push and declined only the additional native review for this candidate. This is not a native-review approval; the global review preference was not changed.
- During that implementation, no integrated agent was run against physical hardware, no pairing key was transferred to the second Mac, and no user permissions or corporate policies were changed. Later trials are recorded separately above; current setup is in [connection-following setup](follow-connection.md).

## Connection-following update (2026-10-23)

User authorized following the bound Keychron connection/reconnection without typing. Peer protocol 2 implements this policy; both Macs must update. Hardware-free regression tests cover no-typing transfers, initial split peripherals, reconnect, stale/ambiguous presence and no retry on the same failed connection. At that update, physical connection-following acceptance was **pending**; earlier typing-based trials did not establish it. The 2026-10-26 user report above adds success evidence without closing independent or robustness acceptance.

## Presence-only follower implementation — 2026-11-03

The follower no longer opens an IOHID keyboard or registers input-value callbacks. The separate diagnostic remains unchanged. Registry identity preserves existing hidapi `DevSrvsID` paths and serial matching, including secondary usage collections. Matching-service ambiguity, notifications without a count change, unavailable snapshots, and clock/session discontinuity are handled conservatively before settled confirmation.

Regression sources cover registry property decoding, serial/path identity, physical Bluetooth versus virtual/USB transport, secondary usage, malformed data, same-count topology replacement, ambiguity and absence. Tests are authored but **not executed**, per user instruction. Native checks/build and independent static review are recorded in `odd/tasks/karabiner-presence.md`; actual device lifecycle and remapping coexistence remain pending. Historical tests below/above do not certify this observer.

## 2026-11-04 — recovery regression report and redesign

The user reported that the previous recovery version demanded co-locating keyboard
and mouse after a screen lock, and later again while switching toward an unlocked
Mac. Recovery also felt slow. This is user-reported negative robustness evidence,
not an independently recorded trace or an identified incident-specific cause.

Source inspection confirmed a blanket alignment gate after any interruption,
repeated full diagnostic mouse probes in the coordination loop, and a Secure Input
gate that did not distinguish destination eligibility from source-only control.
Protocol 3 redesign addresses these mechanisms. Test execution and physical trials
remain intentionally deferred; compilation/static review cannot establish latency
or lock/unlock acceptance.

Code-only checks for this candidate: `cargo check --locked --all-targets`,
`cargo clippy --all-targets --locked -- -D warnings`, `cargo fmt --all -- --check`,
`swift build --package-path macos --build-tests`, and `git diff --check` passed.
No test binary, app, helper, HID operation, network trial, or installation ran.
Independent static review found a pre-write cancellation that consumed the
keyboard connection permanently; a typed zero-write cancellation outcome and
request-bound re-arming resolved that finding in a bounded static recheck.
Actual latency improvements remain unmeasured.
