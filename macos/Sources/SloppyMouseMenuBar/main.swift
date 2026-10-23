import AppKit
import MenuBarCore
import UniformTypeIdentifiers

// Native menu-bar controls: status first, explicit action second, setup and exit last.
// System menus own typography, contrast, keyboard navigation and light/dark appearance.
final class AppDelegate: NSObject, NSApplicationDelegate {
    private var item: NSStatusItem!
    private var timer: Timer?
    private var statusRow: NSMenuItem!
    private var toggleRow: NSMenuItem!
    private var configRow: NSMenuItem!
    private var quitting = false
    private let defaults = UserDefaults.standard
    private lazy var agent = AgentController(executable:
        Bundle.main.bundleURL.appendingPathComponent("Contents/Helpers/sloppymouse"))
    private var config: URL? {
        guard let path = defaults.string(forKey: "agentConfig") else { return nil }
        return URL(fileURLWithPath: path)
    }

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
        item.menu = menu
        statusRow = add("Disabled", action: nil, to: menu)
        menu.addItem(.separator())
        toggleRow = add("Enable Following…", action: #selector(toggleFollowing), to: menu)
        configRow = add("Choose Agent Configuration…", action: #selector(chooseConfig), to: menu)
        add("Setup and Recovery Help", action: #selector(help), to: menu)
        menu.addItem(.separator())
        add("Quit sloppyMouse", action: #selector(quit), to: menu).keyEquivalent = "q"
        refresh()
        let poller = Timer(timeInterval: 0.15, repeats: true) { [weak self] _ in
            guard let self else { return }
            self.agent.poll()
            self.refresh()
            if self.quitting && !self.agent.active { NSApp.reply(toApplicationShouldTerminate: true) }
        }
        timer = poller
        RunLoop.main.add(poller, forMode: .common)
    }

    private func refresh() {
        guard item != nil else { return }
        let status = agent.status.text
        item.button?.toolTip = "sloppyMouse — \(status)"
        statusRow.title = status
        toggleRow.title = agent.active ? "Disable Following" : "Enable Following…"
        toggleRow.isEnabled = !agent.stopping && (agent.active || config != nil)
        configRow.title = config == nil ? "Choose Agent Configuration…" : "Change Agent Configuration…"
        configRow.isEnabled = !agent.active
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

    @objc private func chooseConfig() {
        guard !agent.active else { return }
        NSApp.activate(ignoringOtherApps: true)
        let panel = NSOpenPanel()
        panel.title = "Choose this Mac's agent.json"
        panel.allowedContentTypes = [.json]
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        panel.showsHiddenFiles = true
        if panel.runModal() == .OK, let url = panel.url {
            defaults.set(url.path, forKey: "agentConfig")
        }
    }

    @objc private func toggleFollowing() {
        if agent.active { agent.stop(); return }
        guard let config else { return }
        NSApp.activate(ignoringOtherApps: true)
        let confirmation = NSAlert()
        confirmation.messageText = "Enable physical mouse following?"
        confirmation.informativeText = "Stop any terminal agent first. Keep the mouse's physical switch and a trackpad available. Start the other Mac too. This session lasts up to 12 hours; failures require manual restart."
        confirmation.addButton(withTitle: "Enable Following")
        confirmation.addButton(withTitle: "Cancel")
        guard confirmation.runModal() == .alertFirstButtonReturn else { return }
        do { try agent.start(config: config) }
        catch {
            let alert = NSAlert()
            alert.messageText = "Could not start the bundled agent"
            alert.informativeText = "Rebuild the app and select this Mac's existing agent.json. No automatic retry was made."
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
        guard agent.active else { return .terminateNow }
        quitting = true
        agent.stop()
        return .terminateLater
    }
}

let application = NSApplication.shared
let delegate = AppDelegate()
application.delegate = delegate
application.setActivationPolicy(.accessory)
application.run()
