import AppKit
import MenuBarCore

final class PairingWindow: NSWindowController, NSWindowDelegate {
    var onOffer: ((URL, Int) -> Void)?
    var onBrowse: (() -> Void)?
    var onJoin: ((URL, Int, String, String) -> Void)?
    var onCancel: (() -> Void)?
    private let bindingField = NSTextField(wrappingLabelWithString: "Set up devices on this Mac before pairing.")
    private var localChannel = 1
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

    init(selection: SetupSelection?) {
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 560, height: 560),
                              styleMask: [.titled, .closable], backing: .buffered, defer: false)
        window.title = "Connect to Another Mac"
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
            "Pair once on your local network. Creating or accepting a code will connect this Mac when pairing finishes: the mouse will follow the keyboard. Keep a trackpad available and stop any terminal agent first. Sessions last up to 12 hours.")
        body.addArrangedSubview(intro)
        intro.widthAnchor.constraint(equalTo: body.widthAnchor).isActive = true
        bindingField.setAccessibilityLabel("This Mac's devices and mouse channel")
        body.addArrangedSubview(bindingField)
        bindingField.widthAnchor.constraint(equalTo: body.widthAnchor).isActive = true
        body.addArrangedSubview(row([button("Create Code & Connect", #selector(createCode)),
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
        pairButton = button("Pair & Connect", #selector(join))
        body.addArrangedSubview(offers)
        offers.widthAnchor.constraint(equalTo: body.widthAnchor).isActive = true
        body.addArrangedSubview(row([pin, pairButton]))
        status.isSelectable = true
        status.setAccessibilityLabel("Pairing status")
        body.addArrangedSubview(status)
        status.widthAnchor.constraint(equalTo: body.widthAnchor).isActive = true
        let cancel = NSButton(title: "Cancel", target: self, action: #selector(cancelPairing))
        cancel.keyEquivalent = "\u{1b}"
        body.addArrangedSubview(cancel)
        if let selection {
            binding = selection.binding
            bindingField.stringValue = selection.summary
            localChannel = selection.channel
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
        controls.forEach { $0.isEnabled = !busy && binding != nil }
        pairButton?.isEnabled = !busy && binding != nil && !sessions.isEmpty
        if discovering { status.stringValue = "Looking for a code created on the other Mac…" }
    }

    @objc private func createCode() {
        guard let binding else { showStatus("Set up devices on this Mac before pairing."); return }
        onOffer?(binding, localChannel)
    }
    @objc private func findOffers() { onBrowse?() }
    @objc private func offerSelected() { pin.stringValue = "" }
    @objc private func join() {
        guard let binding else { showStatus("Set up devices on this Mac before pairing."); return }
        let index = offers.indexOfSelectedItem
        guard sessions.indices.contains(index) else { return }
        let entered = pin.stringValue
        pin.stringValue = ""
        guard entered.utf8.count == 8, entered.utf8.allSatisfy({ (48...57).contains($0) }) else {
            showStatus("Enter the 8-digit temporary code shown on the other Mac."); return
        }
        onJoin?(binding, localChannel, sessions[index], entered)
    }
    @objc private func cancelPairing() { onCancel?(); close() }
    func windowShouldClose(_ sender: NSWindow) -> Bool { onCancel?(); return true }
}
