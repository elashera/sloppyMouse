import AppKit
import MenuBarCore

// The main run loop owns every callback; generations prevent cancelled work being adopted.
final class SetupCoordinator {
    private let helper: SetupController
    private let preferences: PairingPreferences
    private var window: SetupWindow?
    private var generation = PairingGeneration()
    private var finishing = false
    private(set) var status: String?
    var canBegin: () -> Bool = { true }
    var onChange: (() -> Void)?
    var onReady: ((SetupSelection) -> Void)?
    var activeChild: Bool { helper.active }
    var busy: Bool { helper.active || window?.window?.isVisible == true }

    init(executable: URL, preferences: PairingPreferences) {
        self.preferences = preferences
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        helper = SetupController(executable: executable,
                                 store: support.appendingPathComponent("sloppyMouse/setup", isDirectory: true))
    }

    func openWindow() {
        guard !finishing, canBegin() else { return }
        if let window, window.window?.isVisible == true { window.present(); return }
        guard !helper.active else { return }
        let window = SetupWindow()
        self.window = window
        window.onScan = { [weak self] in self?.scan() }
        window.onContinue = { [weak self] keyboard, mouse in self?.bind(keyboard: keyboard, mouse: mouse) }
        window.onCancel = { [weak self] in self?.cancel() }
        window.present()
        scan()
    }

    func poll() {
        let wasActive = helper.active
        helper.poll()
        if helper.active != wasActive { changed() }
    }

    func shutdown() { finishing = true; cancel(); window?.close() }

    func refreshPermissions() { window?.refreshPermissions() }

    private func scan() {
        guard !helper.active, !finishing, canBegin() else { return }
        window?.setDevices(keyboards: [], mice: [])
        run(.discover, message: "Looking for connected Bluetooth devices…") { [weak self] event in
            guard let self, case .devices(let keyboards, let mice) = event else { return }
            self.window?.setDevices(keyboards: keyboards, mice: mice)
            if keyboards.isEmpty || mice.isEmpty {
                self.setStatus("A supported keyboard or mouse is missing. Connect both to this Mac in Bluetooth settings, then Scan Again. If access is blocked, allow sloppyMouse in Input Monitoring and reopen the app. Quit any app that exclusively captures the keyboard.")
            } else {
                if keyboards.count > 1 || mice.count > 1 {
                    self.setStatus("Choose your devices, then verify. If similar names are unclear, temporarily disconnect the others from this Mac and Scan Again. No device will switch.")
                } else {
                    self.setStatus("Choose the keyboard and mouse you want to use, then verify. No device will switch.")
                }
            }
        }
    }

    private func bind(keyboard: SetupDevice, mouse: SetupDevice) {
        guard !helper.active, !finishing, canBegin() else { return }
        run(.bind(keyboard: keyboard, mouse: mouse), message: "Verifying your mouse and saving this Mac's setup…") { [weak self] event in
            guard let self, case .ready(let binding, let channel) = event else { return }
            let selection = SetupSelection(binding: binding, channel: channel,
                                           keyboardLabel: keyboard.label, mouseLabel: mouse.label)
            guard selection.isValid else {
                self.setStatus("The saved setup could not be validated. Scan Again and retry; your previous configuration is unchanged.")
                return
            }
            self.preferences.rememberSetup(selection)
            self.setStatus("Devices ready · Mouse channel \(channel) · Following disabled")
            self.window?.close()
            self.changed()
            self.onReady?(selection)
        }
    }

    private func run(_ command: SetupCommand, message: String, completion: @escaping (SetupEvent) -> Void) {
        let token = generation.begin()
        helper.onCompletion = { [weak self] result in
            guard let self, self.generation.accepts(token), !self.finishing else { return }
            switch result {
            case .success(let event): completion(event)
            case .failure:
                self.setStatus("Setup did not complete. Reconnect both Bluetooth devices to this Mac and Scan Again. If access is blocked, allow sloppyMouse in Input Monitoring and reopen it. Your previous configuration is unchanged.")
            }
            self.changed()
        }
        do { try helper.start(command); setStatus(message) }
        catch { setStatus("Could not start device setup. Reopen sloppyMouse and try again. Your previous configuration is unchanged.") }
        changed()
    }

    private func cancel() {
        _ = generation.begin()
        helper.cancel()
        setStatus("Setup cancelled · Previous configuration retained · Following disabled")
        changed()
    }
    private func setStatus(_ message: String) { status = message; window?.showStatus(message); changed() }
    private func changed() { window?.setBusy(helper.active); onChange?() }
}
