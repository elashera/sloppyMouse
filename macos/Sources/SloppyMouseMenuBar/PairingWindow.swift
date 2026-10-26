import AppKit
import MenuBarCore
import UniformTypeIdentifiers

final class PairingWindow: NSWindowController, NSWindowDelegate {
    var onOffer: ((URL, Int) -> Void)?
    var onBrowse: (() -> Void)?
    var onJoin: ((URL, Int, String, String) -> Void)?
    var onCancel: (() -> Void)?
    private let bindingField = NSTextField(labelWithString: "Choose this Mac's local Bluetooth binding")
    private let channel = NSPopUpButton(frame: .zero, pullsDown: false)
    private let offers = NSPopUpButton(frame: .zero, pullsDown: false)
    private let pin = NSSecureTextField(frame: .zero)
    private let code = NSTextField(labelWithString: "")
    private let status = NSTextField(wrappingLabelWithString: "Create a code here, or find the offer created on the other Mac.")
    private var binding: URL?
    private var sessions: [String] = []
    private var controls: [NSControl] = []
    private var busy = false
    private var discovering = false
    private var pairButton: NSButton!

    init(selection: PairingLocalSelection?) {
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 540, height: 430),
                              styleMask: [.titled, .closable], backing: .buffered, defer: false)
        window.title = "Pair with Another Mac"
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
                body.leadingAnchor.constraint(equalTo: content.leadingAnchor, constant: 20),
                body.trailingAnchor.constraint(equalTo: content.trailingAnchor, constant: -20),
                body.topAnchor.constraint(equalTo: content.topAnchor, constant: 20),
                body.bottomAnchor.constraint(lessThanOrEqualTo: content.bottomAnchor, constant: -20)
            ])
        }
        let intro = NSTextField(wrappingLabelWithString:
            "Pair once on your local network. Each Mac keeps its own binding and private credentials. Pairing does not enable mouse following.")
        body.addArrangedSubview(intro)
        bindingField.lineBreakMode = .byTruncatingMiddle
        bindingField.setAccessibilityLabel("This Mac's binding file")
        bindingField.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        let choose = button("Choose Binding…", #selector(chooseBinding))
        body.addArrangedSubview(row([bindingField, choose]))
        channel.addItems(withTitles: ["1", "2", "3"])
        channel.setAccessibilityLabel("This Mac's mouse channel")
        controls.append(channel)
        body.addArrangedSubview(row([NSTextField(labelWithString: "This Mac's mouse channel:"), channel]))
        body.addArrangedSubview(row([button("Create Code", #selector(createCode)),
                                     button("Find Offers", #selector(findOffers))]))
        code.font = .monospacedDigitSystemFont(ofSize: 26, weight: .medium)
        code.isSelectable = true
        code.setAccessibilityLabel("Temporary pairing code")
        body.addArrangedSubview(code)
        offers.addItem(withTitle: "No offers discovered")
        offers.setAccessibilityLabel("Discovered pairing offer")
        offers.target = self
        offers.action = #selector(offerSelected)
        controls.append(offers)
        pin.placeholderString = "8-digit code from the other Mac"
        pin.setAccessibilityLabel("Temporary code from the other Mac")
        pin.widthAnchor.constraint(equalToConstant: 260).isActive = true
        controls.append(pin)
        pairButton = button("Pair", #selector(join))
        body.addArrangedSubview(offers)
        body.addArrangedSubview(row([pin, pairButton]))
        status.isSelectable = true
        status.setAccessibilityLabel("Pairing status")
        status.widthAnchor.constraint(equalTo: body.widthAnchor).isActive = true
        body.addArrangedSubview(status)
        let cancel = NSButton(title: "Cancel", target: self, action: #selector(cancelOperation))
        cancel.keyEquivalent = "\u{1b}"
        body.addArrangedSubview(cancel)
        if let selection {
            binding = selection.binding
            bindingField.stringValue = selection.binding.lastPathComponent
            bindingField.toolTip = selection.binding.path
            channel.selectItem(at: selection.channel - 1)
        }
        updateControls()
        window.center()
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    func present() { showWindow(nil); NSApp.activate(ignoringOtherApps: true); window?.makeKeyAndOrderFront(nil) }
    func showStatus(_ text: String) { status.stringValue = text }
    func clearCode() { code.stringValue = ""; pin.stringValue = "" }
    func showCode(_ value: String, seconds: Int) {
        code.stringValue = value
        showStatus("Enter this temporary code on the other Mac. Expires in \(seconds) seconds.")
    }
    func setBusy(_ value: Bool) { busy = value; updateControls() }
    func setDiscovering(_ value: Bool) { discovering = value; updateControls() }

    func setOffers(_ entries: [PairingOffer]) {
        let selected = offers.indexOfSelectedItem
        let previous = sessions.indices.contains(selected) ? sessions[selected] : nil
        sessions = entries.map(\.session)
        offers.removeAllItems()
        if entries.isEmpty { offers.addItem(withTitle: "No offers discovered") }
        else { offers.addItems(withTitles: entries.map(\.label)) }
        if let previous, let index = sessions.firstIndex(of: previous) { offers.selectItem(at: index) }
        updateControls()
    }

    private func row(_ views: [NSView]) -> NSStackView {
        let stack = NSStackView(views: views)
        stack.orientation = .horizontal
        stack.spacing = 8
        return stack
    }

    private func button(_ title: String, _ action: Selector) -> NSButton {
        let button = NSButton(title: title, target: self, action: action)
        controls.append(button)
        return button
    }

    private func updateControls() {
        controls.forEach { $0.isEnabled = !busy }
        pairButton?.isEnabled = !busy && !sessions.isEmpty
        if discovering { status.stringValue = "Looking for a code created on the other Mac…" }
    }

    @objc private func chooseBinding() {
        let panel = NSOpenPanel()
        panel.title = "Choose this Mac's local binding.json"
        panel.allowedContentTypes = [.json]
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        panel.showsHiddenFiles = true
        guard panel.runModal() == .OK, let url = panel.url else { return }
        binding = url
        bindingField.stringValue = url.lastPathComponent
        bindingField.toolTip = url.path
    }

    @objc private func createCode() {
        guard let binding else { showStatus("Choose this Mac's local binding file first."); return }
        onOffer?(binding, channel.indexOfSelectedItem + 1)
    }
    @objc private func findOffers() { onBrowse?() }
    @objc private func offerSelected() { pin.stringValue = "" }
    @objc private func join() {
        guard let binding else { showStatus("Choose this Mac's local binding file first."); return }
        let index = offers.indexOfSelectedItem
        guard sessions.indices.contains(index) else { return }
        let entered = pin.stringValue
        pin.stringValue = ""
        guard entered.utf8.count == 8, entered.utf8.allSatisfy({ (48...57).contains($0) }) else {
            showStatus("Enter the 8-digit temporary code shown on the other Mac."); return
        }
        onJoin?(binding, channel.indexOfSelectedItem + 1, sessions[index], entered)
    }
    @objc private func cancelOperation() { onCancel?() }
    func windowShouldClose(_ sender: NSWindow) -> Bool { onCancel?(); return true }
}
