# First-run device assistant
Objective: configure the native app without user-created or selected JSON files, then use existing persistent pairing.
Branch: main (user constraint); delivery: local changes, no unsolicited commits/push; checks: compilation/static review only, user owns runtime testing.

## Specs
- S1: "Vale, pues implementa todo que sea como dices asistente de primera configuración, nada de configuración manual. O sea, revisa todo y cambia." A fresh installation discovers supported local Bluetooth devices, lets the user choose explicitly, generates private local configuration, and continues into code pairing without file pickers.
- S2: "Mi idea es que alguien se descargue la aplicación y se genere todo." Persist successful setup and reuse it across launches; preserve existing working pair/configuration, and provide guided reconfiguration without silently replacing it.
- S3: "Entonces, ¿qué hacemos aquí para que ese JSON si hace falta se genere solo? No tengo que crear yo nada." Internal JSON remains an implementation detail. Update normal menus, help, and failure recovery to avoid manual configuration steps.
- Safety: existing scope applies: no switching during setup; no input forwarding, Bluetooth re-pairing, automatic following, remote operations, or overwriting prior user configuration. Existing hardware support boundaries remain explicit.

## Tasks
- T1 [S1,S2] delegated: additive setup-ui helper, bounded discovery/bind protocol and private new binding storage; implemented; cargo check --locked --tests passed; B2 statically resolved. Parallel independent Rust/Swift units justify writers.
- T2 [S1,S2,S3] delegated: native assistant and owned helper lifecycle, first-launch/menu/pairing integration, automatic persistence and legacy preservation; implemented; Swift app/tests compiled (no execution); B1 statically resolved.
- T3 [S3] inline: user docs and final integration; docs updated; final bundle compiled, signed and installed without launch.
- T4 [S1,S2,S3] delegated verifier: static security/lifecycle review, compile only; two blockers resolved after one scoped correction batch and bounded recheck; runtime acceptance pending by user instruction. Risk items 2/4 (private storage, owned-child lifecycle).

## Log
- L1: User request: "Vale, pues implementa todo que sea como dices asistente de primera configuración, nada de configuración manual. O sea, revisa todo y cambia."
- L2: Existing enumerate/bind-bluetooth APIs provide safe explicit selection and diagnostic-only capability checks. Pairing requires identical group/logical IDs, distinct local hosts/channels, and the same physical mouse. Introduce additive setup-ui rather than alter pairing protocol. Existing app style remains native; user liked first version and asks for nontechnical download-and-use setup.
- L3: Prior user constraints retained: remain main, no tests or hardware/UI experimentation; author regressions but do not run them. Compile/build permitted. No commits or pushes in this feature without user request. Forecast exceeds 400 lines; local feature delivery only, no PR planning.

- L4: Rust cargo check --locked and --tests passed; Swift production build and app packaging/signature passed. No tests executed. Independent static verifier in scratch against 4b59ab5 found B1 cached legacy binding survives managed pairing and B2 final product label plus ordinal exceeds Swift 80-scalar bound. Both assigned for one correction batch. RDD remains globally off; assess unassessable due untracked inventory, treated high, independent verification retained.

- L5: B1 now rebases successful pairing to the managed binding and recovers stale cache only from selected managed profile; B2 final labels reserve ordinal space within80 scalars/160bytes. Independent bounded static recheck resolved both. Swift release test compilation required -Xswiftc -enable-testing because existing @testable imports reject bare release --build-tests; corrected compile passed. No suite, helper, UI or hardware executed.

- L6: Final Cargo release/Swift production bundle and strict deep ad-hoc signature passed with no warnings. Installed /Applications/SloppyMouse.app, compared both executables with build; no launch or device discovery. Previous installed app preserved in .local/first-run-installed.VTnIwf/SloppyMouse.app; final build backup/log .local/first-run-final.WMEMq0/. Parent diff/rustfmt checks passed. No commit/push. User next step: open app, Set Up Devices on existing installation; fresh install opens assistant automatically. Manual end-to-end/hardware acceptance remains pending, not claimed.
