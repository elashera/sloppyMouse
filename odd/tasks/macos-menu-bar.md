# macOS menu bar app
Native status and explicit on/off control over the existing Rust agent. Branch: `feat/macos-menu-bar`.
Delivery: exception-ok (user approved one local commit), forecast ~600 authored lines; no push or PR authorized. Runner: `swift test --package-path macos` and Cargo checks.

## Specs
- S1: "si basicamente una app de menu bar para macos." Build a local native menu-bar app, not an iOS app.
- S2: "para tener ahi en la barra ver el estado activar/Desactivar etc" Show actual agent state and explicit start/stop. Preserve existing hardware safety; opening/configuring the app does not activate it.
- S3: "En windows ya veremos como se pone" Defer Windows UI.

## Tasks
- T1 | S1–S3 | inline | implemented and verified; included in this feature commit | Native app, bounded status reader, owned-process lifecycle, tests and build script. Independent verification required for process lifecycle and packaging (risk items 4, 5). No writer trigger.
- T2 | S1–S3 | inline + delegated verification | automated checks passed; visual/physical acceptance pending | Documentation, build and disabled UI smoke check; independent verifier. Single local feature commit authorized by L10; physical/visual acceptance remains separate.

## Log
- L1: User: "ok esto ya funciona, puedes ahora hacer la app para ios menu bar?? para windows ya veremos pero hazla en ios ahora para tener ahi en la barra ver el estado activar/Desactivar etc"
- L2: User clarified: "si basicamente una app de menu bar para macos. En windows ya veremos como se pone,. porq ahora no tenemos una interfaz grafica para la app en generla no?"
- L3: Clean main baseline. Explorer confirmed CLI only and flushed NDJSON. No Rust changes required. AppKit wrapper uses bundled executable and selected existing config; no automatic launch/restart/login installer. Native review switch is globally off; leave it off.
- L4: No hardware activation authorized by implementation. Tests use fake subprocesses; physical Input Monitoring/peer acceptance remains pending. Pure model/process regression tests first.

- L5: Initial RED: Swift test command failed because targets/API did not exist. After implementation, 3 tests passed; no behavioral assertion RED is claimed. Five independent fake-child probes promoted into regression tests; parent spot check: 8/8 passed.
- L6: Independent verifier in fresh /private/tmp/sloppymouse-verify.6aB9EG: Cargo 57 tests, fmt, clippy and release build passed; Swift release and bundle signature/plist passed; no blockers. Rust source/manifests/tests unchanged. RDD disabled/unmanaged, not reactivated.
- L7: Local bundle copied to .local/SloppyMouse.app and strict signature rechecked. Opened via native app control: one SloppyMouseMenuBar process and zero sloppymouse agent processes. Native menu-only AX inspection timed out twice; visual acceptance cannot be claimed. Finder observation did not expose the menu and no unrelated UI was changed. App remains running disabled.
- L8: Risk items 4 (child lifecycle) and 5 (native packaging). Physical/Input Monitoring, actual enable/disable during transfer and two-Mac GUI acceptance remain supervised checks, not automated passes. Forced app crash may orphan the CLI; documented; normal Quit waits. No remote action, DMG, publication or hardware activation.
- L9: Needs user decision before commit: feature exceeds ~400 authored lines; recommend single-feature size exception rather than publishing stacked PRs for this local app. No commit, push or PR made. Rollback: remove new macos/ and script/docs/product/task files and revert this feature's README/AGENTS/gitignore additions; existing Rust functionality unchanged.

- L10: User: "si, incluye instrucciones, choose agent config q selecciono". Approved the proposed single local commit size exception, without push. Verified this Mac has .local/agent.json and .local/mac.json; documented agent.json versus bindings/key, Go to Folder steps and per-Mac selection. No secret contents read or committed.
- L11: Final source unchanged since independent verification. Documentation-only update structurally checked; docs bundled locally and ad-hoc signature reverified. Feature commit: feat(macos): add native menu bar controls; exact resulting identity stored in Engram delivery record. UI/physical acceptance is pending, not a failed automated check.
