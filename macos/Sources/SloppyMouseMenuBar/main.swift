import AppKit
import ServiceManagement
import MenuBarCore

// Native menu-bar controls: status first, explicit action second, setup and exit last.
// System menus own typography, contrast, keyboard navigation and light/dark appearance.
final class AppDelegate: NSObject, NSApplicationDelegate, NSMenuDelegate {
    private var item: NSStatusItem!
    private var timer: Timer?
    private var statusRow: NSMenuItem!
    private var toggleRow: NSMenuItem!
    private var retryRow: NSMenuItem!
    private var loginRow: NSMenuItem!
    private var configRow: NSMenuItem!
    private var pairingRow: NSMenuItem!
    private var savedPairRow: NSMenuItem!
    private var forgetPairRow: NSMenuItem!
    private var permissionRow: NSMenuItem!
    private var quitting = false
    private var connection = ConnectionIntent()
    private let preferences = PairingPreferences()
    private var helperExecutable: URL {
        Bundle.main.bundleURL.appendingPathComponent("Contents/Helpers/sloppymouse")
    }
    private lazy var agent = AgentController(executable: helperExecutable)
    private lazy var pairing = PairingCoordinator(executable: helperExecutable, preferences: preferences)
    private lazy var setup = SetupCoordinator(executable: helperExecutable, preferences: preferences)
    private var config: URL? { preferences.config }

    func applicationDidFinishLaunching(_ notification: Notification) {
        // Launch Services normally reuses the running app; also refuse explicit open -n.
        if let id = Bundle.main.bundleIdentifier,
           NSRunningApplication.runningApplications(withBundleIdentifier: id)
            .contains(where: { $0.processIdentifier != ProcessInfo.processInfo.processIdentifier }) {
            NSApp.terminate(nil)
            return
        }
        item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        item.button?.image = NSImage(systemSymbolName: "computermouse", accessibilityDescription: "sloppyMouse")
        let menu = NSMenu()
        menu.delegate = self
        item.menu = menu
        statusRow = add("Paused", action: nil, to: menu)
        menu.addItem(.separator())
        toggleRow = add("Connect", action: #selector(toggleConnection), to: menu)
        toggleRow.toolTip = "Connect on both Macs to make the mouse follow the keyboard. Keep a trackpad available; stop any terminal agent first."
        let options = NSMenu()
        let optionsRow = add("Connection Options", action: nil, to: menu)
        optionsRow.isEnabled = true
        optionsRow.submenu = options
        loginRow = add("Reconnect at Login", action: #selector(toggleLogin), to: options)
        retryRow = add("Retry Interval While Away", action: nil, to: options)
        let retryMenu = NSMenu()
        for minutes in PairingPreferences.retryIntervals {
            add("\(minutes) minutes", action: #selector(setRetryInterval(_:)), to: retryMenu).tag = minutes
        }
        retryRow.submenu = retryMenu
        pairingRow = add("Change Mac…", action: #selector(openPairing), to: options)
        savedPairRow = add("Select Saved Pair", action: #selector(selectSavedPair), to: options)
        forgetPairRow = add("Forget Pair…", action: #selector(forgetSavedPair), to: options)
        configRow = add("Set Up Devices…", action: #selector(setUpDevices), to: options)
        menu.addItem(.separator())
        permissionRow = add("Input Monitoring (app): Unknown", action: #selector(openInputMonitoring), to: menu)
        permissionRow.toolTip = "Click to open Input Monitoring settings. This checks the menu-bar app, not the bundled agent."
        if #available(macOS 15, *) {
            let network = add("Local Network: Check in Settings…", action: #selector(openLocalNetwork), to: menu)
            network.toolTip = "macOS does not provide a general permission-status check. Open Privacy & Security → Local Network."
        }
        add("Refresh Permission Status", action: #selector(refreshPermissions), to: menu)
        add("Setup and Recovery Help", action: #selector(help), to: menu)
        menu.addItem(.separator())
        add("Quit sloppyMouse", action: #selector(quit), to: menu).keyEquivalent = "q"
        pairing.isFollowing = { [weak self] in self?.agent.active ?? false }
        pairing.setupActive = { [weak self] in self?.setup.busy ?? false }
        pairing.onChange = { [weak self] in self?.refresh() }
        pairing.onRemoveLoginPair = { [weak self] in self?.configureLogin(false) }
        pairing.onPaired = { [weak self] in self?.connectSaved() }
        setup.canBegin = { [weak self] in
            guard let self else { return false }
            return !self.quitting && !self.agent.active && !self.pairing.workflowActive
        }
        setup.onChange = { [weak self] in self?.refresh() }
        setup.onReady = { [weak self] selection in
            guard let self, !self.quitting else { return }
            self.pairing.openWindow(selection: selection)
        }
        refresh()
        refreshPermissions()
        if preferences.localSetup == nil { setup.openWindow() }
        else if preferences.config == nil { pairing.openWindow() }
        else if preferences.resumeAtLogin && SMAppService.mainApp.status == .enabled { connectSaved() }
        else { pairing.loadSaved() }
        let poller = Timer(timeInterval: 0.15, repeats: true) { [weak self] _ in
            guard let self else { return }
            let agentWasActive = self.agent.active
            self.agent.poll()
            if agentWasActive && !self.agent.active { self.pairing.followingDidStop(self.agent.status.text) }
            self.pairing.poll()
            if self.agent.active && !self.agent.stopping && self.agent.status.seekingPeer { self.pairing.refreshPeerAddress() }
            self.setup.poll()
            self.refresh()
            if self.quitting && !self.agent.active && !self.pairing.activeChild && !self.setup.activeChild {
                NSApp.reply(toApplicationShouldTerminate: true)
            }
        }
        timer = poller
        RunLoop.main.add(poller, forMode: .common)
    }

    func menuWillOpen(_ menu: NSMenu) {
        refreshPermissions()
        loginRow.title = preferences.loginPairSelected && SMAppService.mainApp.status != .enabled
            ? "Reconnect at Login (Check Login Items)" : "Reconnect at Login"
    }
    func applicationDidBecomeActive(_ notification: Notification) { refreshPermissions() }

    @objc private func refreshPermissions() {
        permissionRow?.title = PermissionAccess.inputMonitoring().title + " — Settings…"
        setup.refreshPermissions()
    }

    @objc private func openInputMonitoring() {
        PermissionAccess.open(.inputMonitoring)
        refreshPermissions()
    }

    @objc private func openLocalNetwork() { PermissionAccess.open(.localNetwork) }

    private func refresh() {
        guard item != nil else { return }
        let status = agent.active ? agent.status.text : (setup.busy ? (setup.status ?? "Setting up devices…") : (pairing.status ?? setup.status ?? agent.status.text))
        item.button?.toolTip = "sloppyMouse — \(status)"
        statusRow.title = status == "Disabled" ? "Paused · Click Connect on both Macs" : String(status.prefix(100))
        toggleRow.title = agent.active || connection.pending ? "Pause" : "Connect"
        toggleRow.isEnabled = !quitting && !agent.stopping && (agent.active || connection.pending || (!pairing.workflowActive && !setup.busy))
        retryRow.isEnabled = preferences.usesPair && !agent.active && !connection.pending
        for entry in retryRow.submenu?.items ?? [] {
            entry.state = entry.tag == preferences.retryMinutes ? .on : .off
        }
        loginRow.state = preferences.loginPairSelected ? .on : .off
        loginRow.isEnabled = !quitting && preferences.usesPair && !setup.busy &&
            (agent.active || !pairing.workflowActive)
        pairingRow.isEnabled = !quitting && !agent.active && !pairing.workflowActive && !setup.busy
        savedPairRow.isEnabled = !quitting && !agent.active && !pairing.workflowActive && !setup.busy && preferences.profile != nil
        forgetPairRow.isEnabled = !quitting && !agent.active && !pairing.workflowActive && !setup.busy && preferences.profile != nil
        configRow.isEnabled = !quitting && !agent.active && !pairing.workflowActive && !setup.busy
    }

    @discardableResult
    private func add(_ title: String, action: Selector?, to menu: NSMenu) -> NSMenuItem {
        let entry = NSMenuItem(title: title, action: action, keyEquivalent: "")
        entry.target = self
        entry.isEnabled = action != nil
        menu.autoenablesItems = false
        menu.addItem(entry)
        return entry
    }

    @objc private func setUpDevices() {
        guard !agent.active, !pairing.workflowActive, !quitting else { return }
        setup.openWindow()
    }

    @objc private func openPairing() {
        guard !agent.active, !setup.busy, !quitting else { return }
        if preferences.localSetup == nil { setup.openWindow() }
        else { pairing.openWindow() }
    }
    @objc private func selectSavedPair() { pairing.loadSaved(select: true) }
    @objc private func forgetSavedPair() { pairing.forget() }

    @objc private func setRetryInterval(_ sender: NSMenuItem) {
        preferences.retryMinutes = sender.tag
        refresh()
    }

    @objc private func toggleLogin() {
        configureLogin(!preferences.loginPairSelected)
    }

    private func configureLogin(_ enable: Bool) {
        let service = SMAppService.mainApp
        do {
            if enable {
                if service.status != .enabled && service.status != .requiresApproval { try service.register() }
            } else if service.status == .enabled || service.status == .requiresApproval {
                try service.unregister()
            }
            preferences.setLoginPair(enable)
            if enable && service.status == .requiresApproval { SMAppService.openSystemSettingsLoginItems() }
        } catch {
            let alert = NSAlert()
            alert.messageText = "Could not change Reconnect at Login"
            alert.informativeText = "Check sloppyMouse in System Settings → General → Login Items."
            alert.runModal()
        }
        refresh()
    }

    @objc private func toggleConnection() {
        if agent.active { preferences.setLoginPaused(true); connection.cancel(); agent.stop(); return }
        if connection.pending {
            preferences.setLoginPaused(true)
            connection.cancel()
            pairing.cancelConnection()
            refresh()
            return
        }
        guard !pairing.workflowActive, !setup.busy, !quitting else { return }
        if preferences.usesPair {
            preferences.setLoginPaused(false)
            connectSaved()
        } else if let config {
            // Preserve explicitly selected legacy configurations.
            startConnection(config: config)
        } else if preferences.localSetup == nil {
            setup.openWindow()
        } else {
            pairing.openWindow()
        }
    }

    private func connectSaved() {
        guard !agent.active, !pairing.workflowActive, !setup.busy, !quitting else { return }
        let token = connection.begin()
        pairing.loadSaved { [weak self] loaded in
            guard let self, self.connection.finish(token), !self.quitting else { return }
            if loaded, self.preferences.usesPair, let config = self.pairing.profile?.config {
                self.startConnection(config: config, savedPair: true)
            }
            self.refresh()
        }
        refresh()
    }

    private func startConnection(config: URL, savedPair: Bool = false) {
        guard !agent.active, !pairing.workflowActive, !setup.busy, !quitting else { return }
        pairing.followingWillStart()
        do { try agent.start(config: config, savedPair: savedPair, retryMinutes: preferences.retryMinutes) }
        catch {
            pairing.followingDidStop("Could not connect · Check setup and permissions, then retry Connect")
            let alert = NSAlert()
            alert.messageText = "Could not connect"
            alert.informativeText = "Reopen sloppyMouse and try again. If setup is unavailable, choose Connection Options → Set Up Devices. No automatic retry was made."
            alert.runModal()
        }
    }

    @objc private func help() {
        if let url = Bundle.main.url(forResource: "menu-bar", withExtension: "md") {
            NSWorkspace.shared.open(url)
        }
    }

    @objc private func quit() { NSApp.terminate(nil) }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        quitting = true
        connection.cancel()
        setup.shutdown()
        pairing.shutdown()
        agent.stop()
        return agent.active || pairing.activeChild || setup.activeChild ? .terminateLater : .terminateNow
    }
}

let application = NSApplication.shared
let delegate = AppDelegate()
application.delegate = delegate
application.setActivationPolicy(.accessory)
application.run()
