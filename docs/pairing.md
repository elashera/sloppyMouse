# Pair two Macs once

Pairing establishes saved trust between the apps and never changes Bluetooth pairing. The app's **Create Code & Connect** / **Pair & Connect** actions explicitly start mouse following after successful pairing; the underlying CLI pairing protocol remains non-switching. No key file needs to be copied between Macs. This implementation is experimental: the native pairing app has been built locally, but automated execution and two-Mac acceptance of the new flow are still pending.

## First pairing

Use the updated app on both Macs on the same IPv4 LAN. Allow local-network access through the normal macOS UI if prompted; never disable a firewall or bypass managed-device policy. Stop any terminal agents and disable following before pairing.

1. Choose **Connect** on both Macs (or **Connection Options → Change Mac…** to replace a pair).
2. Complete the [device assistant](menu-bar.md#first-run-setup) if prompted. Choose the keyboard and mouse connected to this Mac; the app verifies the mouse channel and generates local configuration. Repeat on the other Mac after switching the peripherals there. Mouse channels are independent of keyboard profiles. No JSON file is selected or shared.
3. On the first Mac, choose **Create Code & Connect**. Keep its pairing window open.
4. On the second Mac, click **Find Offers**, select the first Mac's offer and enter its eight-digit code, including leading zeros, then click **Pair & Connect**.
5. Successful pairing closes the window and connects automatically, as stated above the pairing buttons. The mouse can now follow the keyboard; keep the physical switch/trackpad available. There is no separate Enable Following action. If connection fails, the pair remains saved: choose Connect again, not a new pairing code.

The code expires after two minutes and allows one connection attempt. An incorrect code, interruption or malformed attempt ends that offer; start a fresh code explicitly. Discovery names are only hints, not trusted identities. Do not send codes through public chat or retain helper output in logs.

## What persists

The assistant stores private local device setup under `~/Library/Application Support/sloppyMouse/setup/`. Once pairing succeeds, the paired profile contains its own binding copy; the original test/repository file is no longer needed by that new pair. Do not delete application-support data.

The app stores a private local profile under `~/Library/Application Support/sloppyMouse/pairs/`, outside the installed application. It contains a fresh random shared credential, a copy of **this Mac's** binding, follower configuration and peer-discovery identifiers. The temporary code is not the saved credential.

Closing the app, rebooting or replacing the app bundle does not delete this profile. The app remembers it and re-resolves the saved peer's network address before following starts, so an IPv4 address change does not itself require pairing again. Both apps must be open for saved-peer discovery. Launching the app still does not start following. After reboot, open both apps and click **Connect** on each; there is no login item or automatic session restoration.

**Connect** reloads and resolves the saved relationship after a temporary failure. **Connection Options → Select Saved Pair** only selects a retained pair without connecting. **Connection Options → Forget Pair…** requires confirmation and removes only this Mac's managed profile. It does not remotely erase the other Mac. To fully remove the relationship, forget it on both Macs. An earlier manual configuration, if retained, is a separate credential and is not revoked by forgetting the new profile.

The app never overwrites the original `.local/agent.json`, bindings or key. An existing legacy selection is retained for compatibility; new app setup uses the assistant. Removing app-support data or forgetting the relationship requires pairing again; changing macOS privacy permissions is a separate matter.

## If pairing does not finish

| Symptom | Safe action |
|---|---|
| No offer found | Check both apps, an active code window, IPv4 LAN, Bonjour/local-network permission and permitted firewall rules. Discovery does not cross every VLAN/VPN or isolated Wi-Fi network. |
| Code rejected or expired | Create a new code on the first Mac; enter it once on the other. Do not reuse an old offer. |
| Device/group/channel mismatch | Use **Set Up Devices…** on each Mac to select the same physical peripherals on their respective Bluetooth channels, then pair again. The app does not overwrite mismatches or copy remote OS selectors. |
| Saved peer unavailable | Open its app and retry explicitly. Do not re-pair just because its address changed. |
| Incomplete/uncertain pairing | Check both Macs. If only one shows the **new** pairing, forget that new pair there before creating another code. Do not delete an unrelated older working configuration. |
| Managed profile invalid | Do not weaken file permissions or move a different computer's profile into place. Use **Set Up Devices…** and pair again; forget a broken saved pair only explicitly. |

Commitment is local, not a distributed transaction: a last-message failure can leave one Mac with a new profile and the other without confirmation. Failed work never silently changes this app's selected configuration. Private incomplete artifacts may remain after a crash; do not treat their mere existence as an active pair.

## Security and implementation boundary

- Bonjour advertises an explicit offer or saved opaque service identifier. It never advertises the code, credential or hardware unit identifiers, and it does not authenticate a peer.
- OPAQUE authenticates knowledge of the short code; the offering helper creates its temporary password record locally and accepts no remote registration. A domain-separated key establishes a separate Noise pairing channel for confirmation, metadata checks and delivery of a fresh random follower credential.
- The existing follower retains its protocol-2 identity, channel and one-write guards. Pairing roles are temporary, not a fixed mouse master.
- Managed profile directories are private (`0700`), files private (`0600`); the helper validates managed paths and refuses symlinks/unsafe files. New pairing never overwrites an existing profile.
- `opaque-ke` has a historical independently audited lineage, **not an independent audit of this app or its current dependency version**. This implementation still needs executed security/regression checks before a readiness claim.

## Helper interface

`sloppymouse pair-ui --store ABSOLUTE_PAIRS_DIRECTORY` is the app's one-operation helper. It consumes one bounded version-1 NDJSON command from a private stdin pipe with `action` set to `offer`, `join`, `load`, `prepare` or `forget`, and emits bounded events using `state`. The UI accepts a successful result only after normal exit with status zero. `offer`/`join` are explicit network actions; `prepare` updates only the managed runtime endpoint, and none of these actions switches hardware.

Keep stdin open for an active operation. Closing it or cancelling terminates the offer. Never place a code or durable credential in arguments, environment variables, shell history or captured logs. The existing `pair-key` and `agent-init` commands remain available for the [manual CLI setup](follow-connection.md); they are not required to transfer a key for the native pairing flow.

## Local setup helper

`sloppymouse setup-ui --store ABSOLUTE_SETUP_DIRECTORY` accepts one bounded version-1 NDJSON request with `action` set to `discover` or `bind`. Discovery lists supported local Bluetooth collections; binding re-enumerates the explicitly selected paths and queries mouse capabilities before creating a new private local configuration. It never sends a host-switch command. The UI adopts the result only after successful exit and validated output; failures retain the previous selection.
