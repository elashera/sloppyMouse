# Follow the Keychron connection
Implement presence-driven mouse following without typing. Branch: main (explicit user instruction).
Delivery: single local work-unit commit on main, following the user's explicit no-branch delivery direction; no new branch or remote operation. Tests: Cargo and Swift hardware-free suites. Estimated ~350 authored lines before documentation.

## Specs
- S1: "pon que le siga la conectar el keycrhon y listo venga hazlo" — follow the bound keyboard's stable connection without typing, including reconnect and initial split peripherals.
- S2: "si se reconecta a ese pc ... q mas me da q recupere el raton" — reconnection is a valid destination signal; do not require proof of deliberate profile switching.
- S3: "deja de crear putas ramas" — stay on main; preserve identity, one-write and verified-arrival safeguards.

## Tasks
- T1 | S1–S3 | inline | verified | Native stable-presence evidence, v2 peer agreement, coordinator and regression tests; own checks then independent verifier (risk 3/4). No writer trigger.
- T2 | S1–S3 | inline + delegated build | built and installed; user owns physical acceptance | Update docs/help, build app; physical acceptance and updating the other Mac remain explicit pending gates.

## Log
- L1: User: "tio no entiendo que caso es ese pero olvidalo, pon que le siga la conectar el keycrhon y listo venga hazlo"
- L2: User clarified reconnection is intentionally a trigger. No optional typing mode requested. Clean main baseline 2dcd8b9. Explorer found activity-only quarantine, startup co-location baseline and activity TTL in source write guard; all must change together. Keep diagnostic events non-authorizing.
- L3: Design: native content-free stable-presence heartbeat after existing two-second settling; fresh peer evidence; mouse owner from unique verified control; one attempt per destination connection token retained across resets. Peer protocol v2 explicitly rejects old peers. No hardware activation or remote access during checks.

- L4: RED observed: new zero-typing startup test failed with "connected keyboard must request the mouse without typing" before policy changes. GREEN: 62 Cargo tests, fmt and clippy pass (removed unused mut flagged by first clippy run). Native stable-presence/connection-token test included.
- L5: Independent fresh-scratch verification passed S1–S3, 62 Cargo tests, 8 Swift tests, fmt, clippy, release app and strict signature. Two additional two-core probes pass candidate/fail baseline; three rejected CLI invocations preserved exact output/status/file hashes. Promoted both probes; parent rerun passed. No real agent/hardware/remote peer activation. RDD remains globally disabled/unmanaged.
- L6: Risk items 3/4/5: peer protocol, asynchronous native evidence and app packaging. Both Macs must update to v2; no physical acceptance claimed. Keep one coherent local main commit with regression probes, matching user-directed delivery; no push authorized for this new change.

- L7: Updated /Applications/SloppyMouse.app and .local/SloppyMouse.app, retaining both prior bundles under .local/*-before-connection.app. No running hardware agent was interrupted. Installed helper help confirms connection-follow mode. Native UI launch unavailable (native pipe startup failed); app was not confirmed reopened. Initial install shell failed before moves because zsh `path` loop variable overwrote PATH; reran remaining file-copy operations with absolute commands, preserving backups.
- L8: User: "no hagas pruebas, ya probare yo centrate en el codigo". Stop all further tests, UI launch attempts and hardware validation; user owns acceptance. Prior verification above had already completed. No further test run after this instruction. Code and app update complete; commit on main, no new branch or push.
