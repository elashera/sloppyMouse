import AppKit
import MenuBarCore

final class SetupWindow: NSWindowController, NSWindowDelegate {
    var onScan: (() -> Void)?
    var onContinue: ((SetupDevice, SetupDevice) -> Void)?
    var onCancel: (() -> Void)?
    private let keyboards = NSPopUpButton(frame: .zero, pullsDown: false)
    private let mice = NSPopUpButton(frame: .zero, pullsDown: false)
    private let status = NSTextField(wrappingLabelWithString: "")
    private let permissionStatus = NSTextField(labelWithString: "")
    private var keyboardDevices: [SetupDevice] = []
    private var mouseDevices: [SetupDevice] = []
    private var scan: NSButton!
    private var proceed: NSButton!
    private var busy = false

    init() {
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 580, height: 650),
                              styleMask: [.titled, .closable], backing: .buffered, defer: false)
        window.title = "Set Up sloppyMouse"
        window.isReleasedWhenClosed = false
        super.init(window: window)
        window.delegate = self
        let body = NSStackView()
        body.orientation = .vertical
        body.alignment = .leading
        body.spacing = 12
        body.translatesAutoresizingMaskIntoConstraints = false
        window.contentView?.addSubview(body)
        if let content = window.contentView {
            NSLayoutConstraint.activate([
                body.leadingAnchor.constraint(equalTo: content.leadingAnchor, constant: 24),
                body.trailingAnchor.constraint(equalTo: content.trailingAnchor, constant: -24),
                body.topAnchor.constraint(equalTo: content.topAnchor, constant: 24),
                body.bottomAnchor.constraint(lessThanOrEqualTo: content.bottomAnchor, constant: -24)
            ])
        }
        let title = NSTextField(labelWithString: "Your devices, on this Mac")
        title.font = .systemFont(ofSize: 20, weight: .semibold)
        body.addArrangedSubview(title)
        addText("Connect your already-paired Keychron keyboard and Logitech mouse to this Mac over Bluetooth. Choose each device below.", to: body)
        addPicker("Keychron keyboard", picker: keyboards, to: body)
        addPicker("Logitech mouse", picker: mice, to: body)
        let actions = NSStackView()
        actions.spacing = 8
        scan = NSButton(title: "Scan Again", target: self, action: #selector(scanAgain))
        proceed = NSButton(title: "Verify and Continue", target: self, action: #selector(continueSetup))
        proceed.bezelStyle = .rounded
        proceed.keyEquivalent = "\r"
        actions.addArrangedSubview(scan)
        actions.addArrangedSubview(proceed)
        body.addArrangedSubview(actions)
        body.addArrangedSubview(status)
        status.widthAnchor.constraint(equalTo: body.widthAnchor).isActive = true
        status.setAccessibilityLabel("Device setup status")
        body.addArrangedSubview(permissionStatus)
        permissionStatus.setAccessibilityLabel("Input Monitoring permission for the menu-bar app")
        let permissions = NSButton(title: "Open Input Monitoring Settings…", target: self, action: #selector(openPermissions))
        body.addArrangedSubview(permissions)
        addText("This checks the menu-bar app. The bundled agent checks its own access when following starts. After granting access, quit and reopen if macOS asks.", to: body)
        addText("Verification reads your mouse's current channel; it never switches devices. Your setup is saved automatically. Next, pair with your other Mac using a temporary code.", to: body)
        let cancel = NSButton(title: "Not Now", target: self, action: #selector(cancelSetup))
        cancel.keyEquivalent = "\u{1b}"
        body.addArrangedSubview(cancel)
        setDevices(keyboards: [], mice: [])
        refreshPermissions()
        window.center()
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }
    func present() { showWindow(nil); NSApp.activate(ignoringOtherApps: true); window?.makeKeyAndOrderFront(nil) }
    func showStatus(_ text: String) { status.stringValue = text }
    func refreshPermissions() { permissionStatus.stringValue = PermissionAccess.inputMonitoring().title }
    func windowDidBecomeKey(_ notification: Notification) { refreshPermissions() }
    func setBusy(_ value: Bool) { busy = value; updateControls() }
    func setDevices(keyboards: [SetupDevice], mice: [SetupDevice]) {
        keyboardDevices = keyboards
        mouseDevices = mice
        populate(self.keyboards, devices: keyboards, placeholder: "Choose your keyboard")
        populate(self.mice, devices: mice, placeholder: "Choose your mouse")
        updateControls()
    }

    private func populate(_ picker: NSPopUpButton, devices: [SetupDevice], placeholder: String) {
        picker.removeAllItems()
        picker.addItem(withTitle: placeholder)
        // Even a single result needs a deliberate selection; names alone are not identities.
        for (index, device) in devices.enumerated() {
            let duplicate = devices.filter { $0.label == device.label }.count > 1
            picker.addItem(withTitle: duplicate ? "\(device.label) (device \(index + 1))" : device.label)
        }
        picker.selectItem(at: 0)
    }
    private func addPicker(_ title: String, picker: NSPopUpButton, to body: NSStackView) {
        body.addArrangedSubview(NSTextField(labelWithString: title))
        picker.target = self
        picker.action = #selector(selectionChanged)
        picker.setAccessibilityLabel(title)
        body.addArrangedSubview(picker)
        picker.widthAnchor.constraint(equalTo: body.widthAnchor).isActive = true
    }
    private func addText(_ value: String, to body: NSStackView) {
        let text = NSTextField(wrappingLabelWithString: value)
        text.textColor = .secondaryLabelColor
        body.addArrangedSubview(text)
        text.widthAnchor.constraint(equalTo: body.widthAnchor).isActive = true
    }
    private func updateControls() {
        keyboards.isEnabled = !busy && !keyboardDevices.isEmpty
        mice.isEnabled = !busy && !mouseDevices.isEmpty
        scan?.isEnabled = !busy
        proceed?.isEnabled = !busy && keyboards.indexOfSelectedItem > 0 && mice.indexOfSelectedItem > 0
    }
    @objc private func selectionChanged() { updateControls() }
    @objc private func scanAgain() { onScan?() }
    @objc private func continueSetup() {
        let keyboardIndex = keyboards.indexOfSelectedItem - 1, mouseIndex = mice.indexOfSelectedItem - 1
        guard !busy, keyboardDevices.indices.contains(keyboardIndex), mouseDevices.indices.contains(mouseIndex) else { return }
        onContinue?(keyboardDevices[keyboardIndex], mouseDevices[mouseIndex])
    }
    @objc private func openPermissions() {
        PermissionAccess.open(.inputMonitoring)
        refreshPermissions()
    }
    @objc private func cancelSetup() { onCancel?(); close() }
    func windowShouldClose(_ sender: NSWindow) -> Bool { onCancel?(); return true }
}
