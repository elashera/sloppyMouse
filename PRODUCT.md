# Product
<!-- impeccable:product-schema 1 -->

## Platform
Native macOS menu-bar utility. Windows UI is explicitly deferred.

## Product Purpose
sloppyMouse makes a physical Logitech mouse follow the computer selected by a Keychron keyboard, using the bound keyboard's stable destination connection as the positive signal, without requiring typing. Reconnection intentionally counts.

## Users and Operating Context
An ordinary logged-in user switching between two already-paired Macs. The user confirmed a menu-bar app to see status and enable or disable the existing follower.

## Capabilities and Constraints
The existing Rust CLI owns hardware and authenticated peer coordination. The menu-bar app controls only its own child process and opens disabled by default. The user can enable login restoration for one saved pair. No key contents, pointer movement, clipboard, cloud, Logitech services, auto-start installer or remote administration. Configuration and secrets stay local. Windows UI is not part of this change.

## Evidence
See [the evidence ledger](docs/evidence.md) for physical acceptance. On 2026-10-26 the user reported connection-following working after correcting permissions. This is not independent verification of permission attribution, both-direction coverage or robustness; those boundaries remain explicit.
