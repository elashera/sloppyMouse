# macOS menu bar

The native app controls the connection-following Rust agent: connect the Keychron to a Mac and the mouse follows after at least 500 ms of settling on an ordinary connection, without typing. Both Macs need protocol 3; rebuild both agents/apps after updating, keeping local configuration files. Windows UI is not implemented.

## First-run setup

Open the app on each Mac. The assistant discovers supported **Bluetooth Keychron keyboards and Logitech mice** already connected to that Mac. You do not create, edit or choose a JSON file.

1. Connect the keyboard and mouse to this Mac using their physical switches. If necessary, pair them in macOS Bluetooth settings first; the app never changes Bluetooth pairing.
2. Select the keyboard and mouse explicitly. Refresh if a device was asleep or disconnected. Multiple devices are never silently treated as the same physical unit.
3. Continue to verify the mouse and save devices. The app queries its identity, switching capability and current mouse channel without switching it. It generates private local configuration automatically.
4. Continue to [code pairing](pairing.md), repeating setup on the other Mac with its own Bluetooth channel. No configuration file is transferred.
5. The pairing actions explicitly connect when pairing succeeds. Keep a trackpad and the physical switch available: the mouse can now follow the keyboard. There is no separate Enable Following step.

Successful setup is remembered. **Set Up Devices…** lets you return to device selection when a device changes or a local identifier becomes stale. Missing or invalid saved setup returns you to the assistant. A cancelled or failed replacement does not change the currently selected working pair.

Existing selected configurations and saved pairs are preserved; they are not overwritten or deleted during onboarding. Advanced CLI configuration remains available for contributors, but the normal app has no JSON file picker.

## Permissions

The menu and setup assistant show **Input Monitoring (app)** as Granted, Not granted, Not requested, or Unknown. Click the menu status or **Open Input Monitoring Settings…** to go directly to **System Settings → Privacy & Security → Input Monitoring**. If this app has not requested access yet, that explicit action also invokes macOS's normal consent prompt. Permissions are never requested just by checking the status.

Status refreshes when opening the menu, returning to the app, or choosing **Refresh Permission Status**. Allow sloppyMouse in Settings; if macOS asks you to quit and reopen, follow that instruction before enabling following again. Granting permission never starts following automatically.

This status checks the menu-bar process, not the bundled Rust agent. The agent retains its own permission and device guards: app permission is not proof of helper access or hardware readiness. Exclusive keyboard access by another app is not a permission denial.

On macOS 15+, **Local Network: Check in Settings…** opens the separate network permission page. No Granted/Denied badge is invented: [Apple documents that there is no general API for querying local-network access](https://developer.apple.com/documentation/technotes/tn3179-understanding-local-network-privacy). No extra network probe is started. If a settings shortcut is unavailable, navigate manually to Privacy & Security and the named page.

## Build and open

On macOS 13 or later with Swift 5.9+ and the existing Rust toolchain:

```sh
./scripts/build-macos-app.sh
open /Applications/SloppyMouse.app
```

The local build is ad-hoc signed, not notarized or a distribution installer. It bundles the Rust executable; the installation uses no PATH lookup, external runtime or account and registers no login item. It never contains your bindings or pairing key. `build-macos-app.sh` compiles the **current local checkout** in release mode, stages and verifies the bundle, gracefully closes the installed app, waits for its helper to stop, and installs `/Applications/SloppyMouse.app`. It does not fetch Git changes, launch the app, run tests, or enable following. Repeat it after changing source; no manual removal of `.local/SloppyMouse.app` is needed. The previous installed bundle is retained in the printed `/Applications/.sloppymouse-install.*/Previous.app` location. Application Support data and preferences are untouched. If the app/helper does not exit, installation stops without force-killing it. No sudo or DMG is used; an unwritable Applications folder fails safely. Ad-hoc signing can still require renewed privacy permissions.

For development without replacing the installed app:

```sh
./scripts/dev-macos-app.sh         # Debug bundle in .local/dev/SloppyMouse.app
./scripts/dev-macos-app.sh --open  # Build and explicitly launch it
```

Quit the app before replacing/opening the dev bundle. Previous dev bundles are retained under `.local/dev/previous.*/`. Development uses the same bundle identifier, preferences and saved pairs, **not an isolated profile**; do not run both copies together. There is no automatic watcher. Launching a fresh configuration opens setup and may start read-only device discovery. Both scripts support `--help`.

Interrupted builds can leave a `.local/macos-install.lock` or `.local/macos-dev.lock` directory. Inspect the running process and any printed transaction/backup before removing a stale lock; do not remove a lock belonging to an active build.

## Use

1. Open the mouse icon in the menu bar. The default launch state is paused.
2. Choose **Connect** on both Macs. A saved pair tries its last address immediately. If the peer is offline or its address changes, the app keeps looking for its saved Bonjour service. Without a configuration, Connect opens the device/pairing assistant. **Create Code & Connect** and **Pair & Connect** explicitly authorize connecting after successful pairing.
3. Connect activates mouse following without a second confirmation. Stop terminal agents manually first and keep a trackpad and the physical mouse switch available. The bundled agent still enforces the existing permission, identity and authenticated-peer guards.
4. Connected means authenticated, **not** ready. The baseline identifies the mouse owner. A stable keyboard connection selects the destination without typing. Follow the [two-Mac procedure](follow-connection.md).
5. **Pause** cancels a pending connection or terminates only this app's agent. Late preparation results cannot start a paused session. The app waits for child exit before allowing another connection. **Quit sloppyMouse** also cancels pending work and waits for its owned children.

**Connection Options** contains **Change Mac…**, **Select Saved Pair**, **Forget Pair…** and **Set Up Devices…**. Selecting a saved pair or opening settings never starts following. Legacy manually selected configurations remain supported by Connect.

### Reconnect after restarting the Macs

On **each Mac**, choose **Connection Options → Reconnect at Login** once for the selected pair. If macOS asks for approval, allow sloppyMouse under **System Settings → General → Login Items**. The app opens after user login and reconnects to that pair, even when the Macs start at different times. This option also restores the connection when you reopen the app yourself. **Pause** persists across launches until you choose **Connect**. Turning off **Reconnect at Login** removes the login item.

For a saved pair, the Mac that initiates the connection tries six times in quick succession, then searches every 30 minutes until the connection returns. The other Mac keeps listening. While paused, choose **Connection Options → Retry Interval While Away** on each Mac to select 5, 15, 30 or 60 minutes. To search immediately, choose **Pause** then **Connect** on the Mac showing the retry interval.

Both Macs must be awake and logged in for a transfer. The saved credential authenticates the peer after every reconnect. Bonjour supplies an address after a network change. Neither a fixed IP nor the Mac’s network hardware address is required.


## Recovery and limitations

- Following observes physical keyboard presence through IOKit, not input events, to avoid competing with Karabiner. Two-Mac coexistence still needs [manual acceptance](follow-connection.md#manual-acceptance-still-required). The separate CLI input diagnostic can still conflict with exclusive keyboard access.

- If no supported devices appear, connect them to this Mac over Bluetooth, wake them, and refresh. USB/receiver devices and other keyboard vendors are not certified by this assistant.
- If verification fails, check the selected devices and macOS permissions, then retry explicitly. Do not create or edit configuration files as a workaround.

- For saved-pair discovery, expiry, forgetting and incomplete pairing, see [pairing recovery](pairing.md#if-pairing-does-not-finish). Local-network permission and Input Monitoring are separate; pairing itself does not read the keyboard or move the mouse.

- A saved-pair session stays alive while the app owns its helper. Manual configurations retain their 12-hour menu-bar limit. A broken transport reconnects within the existing process.
- The status identifies which Mac lacks keyboard observation or whether neither Mac can verify the mouse. Wake the mouse and check its physical channel if prompted. An uncertain transfer is retained across restarts of updated saved-pair apps. Use the physical mouse switch to complete arrival on the intended destination if needed.
- Disabling during a transfer cannot undo a command already sent. Use the physical switch if the result is uncertain. Disabling here does not remotely stop the other Mac.
- Check **System Settings → Privacy & Security → Input Monitoring** if startup fails. A bundled process may have different permission attribution from the Terminal build. Grant access only through macOS's normal UI and restart manually; never bypass policy. Both-Mac permission and hardware acceptance must be tested separately.
- Do not run a terminal agent alongside the app. Duplicate ordinary app launches are rejected, but the existing CLI has no cross-process lock. The app does not kill or take ownership of unrelated processes.
- Closing the saved-pair app revokes its helper’s pipe lease, including after an app crash. Normal Quit waits for the helper to exit. For legacy manual configurations, inspect Activity Monitor after a forced quit.
- Awake source-only release and automatic reconnection are implemented but need supervised lock/sleep acceptance. Sleep, permission loss and user switching remain non-authorizing until fresh permitted evidence is available.

## Developer checks

`swift test --package-path macos` uses a fake child and never operates hardware. Cargo checks remain required. UI startup checks must leave following disabled; physical switching is separate supervised acceptance.
