# macOS menu bar

The native app controls the connection-following Rust agent: connect the Keychron to a Mac and the mouse follows after about two seconds of settling, without typing. Both Macs need protocol 2; rebuild both agents/apps after updating, keeping local configuration files. Windows UI is not implemented.

## Pair once from the app

Use **Pair with Another Mac…** on both Macs and follow [persistent code pairing](pairing.md). The app remembers the relationship across restarts and updates; you do not transfer a key file. Pairing never enables following. Existing local bindings are still required, and each Mac keeps its own device selectors.

## Existing manual configuration (advanced)

Select **`agent.json` inside this Mac's repository `.local` folder**. Do not select `mac.json` (device bindings) or `pair.key` (the private pairing secret). The agent configuration refers to those files already.

In **Choose Agent Configuration…**:

1. Press **⌘⇧G** (Go to Folder).
2. Paste the absolute path to this repository's `.local` directory and press Return.
3. Select **agent.json** and click **Open**.

Choosing a file does not activate following. Next use **Enable Following…**, confirm with manual recovery available, and start the existing agent on the other Mac. Each Mac must select its own local `agent.json`; never copy another Mac's bindings or configuration. If `agent.json` does not exist, follow [configuration setup](follow-connection.md#3-configure-addresses-and-channels) first.

## Build and open

On macOS 13 or later with Swift 5.9+ and the existing Rust toolchain:

```sh
./scripts/build-macos-app.sh
open .local/SloppyMouse.app
```

The local build is ad-hoc signed, not notarized or a distribution installer. It bundles the Rust executable; no PATH lookup, external runtime, account or login item is used. It never contains your bindings or pairing key. To rebuild, quit the app and move the previous `.local/SloppyMouse.app` aside first. No DMG is generated.

## Use

1. Open the mouse icon in the menu bar. The app always opens **Disabled**.
2. Use the saved pair, create one with **Pair with Another Mac…**, or select this Mac's existing `.local/agent.json` with **Choose Agent Configuration…**. Manual selection remembers only its path and does not alter that file; relative binding/key paths stay relative to its JSON. Managed pairing stores its own private profile instead.
3. Stop terminal agents manually first. Keep a trackpad and the physical mouse switch available. **Enable Following…** asks for confirmation before starting the bundled agent with `--execute`. Start the other Mac too; existing startup retries remain bounded.
4. Connected means authenticated, **not** ready. The baseline identifies the mouse owner. A stable keyboard connection selects the destination without typing. Follow the [two-Mac procedure](follow-connection.md).
5. **Disable Following** terminates only this app's child. The app shows stopping until exit is observed. **Quit sloppyMouse** also cancels discovery and waits for its owned follower/pairing helper to stop.

A transfer attempt is not arrival: the menu only reports verified arrival for a `mouse_arrival_confirmed` event with `locally_verified: true`. Unknown events cannot establish readiness. The app never stores raw events, key values, or raw error logs.

## Recovery and limitations

- For saved-pair discovery, expiry, forgetting and incomplete pairing, see [pairing recovery](pairing.md#if-pairing-does-not-finish). Local-network permission and Input Monitoring are separate; pairing itself does not read the keyboard or move the mouse.

- Sessions last at most 12 hours. Exit, peer failure or invalid output never automatically restarts a session. Restore devices manually and enable again.
- Disabling during a transfer cannot undo a command already sent. Use the physical switch if the result is uncertain. Disabling here does not remotely stop the other Mac.
- Check **System Settings → Privacy & Security → Input Monitoring** if startup fails. A bundled process may have different permission attribution from the Terminal build. Grant access only through macOS's normal UI and restart manually; never bypass policy. Both-Mac permission and hardware acceptance must be tested separately.
- Do not run a terminal agent alongside the app. Duplicate ordinary app launches are rejected, but the existing CLI has no cross-process lock. The app does not kill or take ownership of unrelated processes.
- A forced app crash or Force Quit can leave the child running. Normal Quit waits for exit; after an abnormal exit inspect Activity Monitor and stop the leftover `sloppymouse` process before enabling again. This is not an unattended service.
- Stop both agents before sleep, lock or user switching. Existing experimental robustness boundaries remain unchanged.

## Developer checks

`swift test --package-path macos` uses a fake child and never operates hardware. Cargo checks remain required. UI startup checks must leave following disabled; physical switching is separate supervised acceptance.
