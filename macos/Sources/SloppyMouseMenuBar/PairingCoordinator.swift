import AppKit
import MenuBarCore

// All callbacks and polling stay on the main thread. A generation invalidates cancelled work.
final class PairingCoordinator {
    let preferences: PairingPreferences
    private let helper: PairingController
    private let discovery = PairingDiscovery()
    private var window: PairingWindow?
    private var generation = PairingGeneration()
    private var resolving = false
    private var expiry: Date?
    private var offeredCode: String?
    private var lastSeconds: Int?
    private var finishing = false
    private var pairedInWindow = false
    var setupActive: () -> Bool = { false }
    var isFollowing: () -> Bool = { false }
    var onChange: (() -> Void)?
    var onRemoveLoginPair: (() -> Void)?
    var onPaired: (() -> Void)?
    private(set) var profile: PairingProfile?
    private(set) var status: String?
    var busy: Bool { helper.active || resolving }
    var activeChild: Bool { helper.active }
    var workflowActive: Bool { busy || window?.window?.isVisible == true }

    init(executable: URL, preferences: PairingPreferences) {
        self.preferences = preferences
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        helper = PairingController(executable: executable,
                                   store: support.appendingPathComponent("sloppyMouse/pairs", isDirectory: true))
        discovery.onOffers = { [weak self] entries in
            self?.window?.setOffers(entries)
            if !entries.isEmpty { self?.window?.setDiscovering(false) }
        }
        discovery.onStatus = { [weak self] message in
            guard let self, !self.finishing else { return }
            self.window?.setDiscovering(false)
            if self.offeredCode != nil { self.cancel(message: message) }
            else { self.setStatus(message) }
        }
    }

    func poll() {
        let wasActive = helper.active
        helper.poll()
        if wasActive != helper.active { changed() }
        if let expiry, let offeredCode {
            let seconds = max(0, Int(ceil(expiry.timeIntervalSinceNow)))
            if seconds == 0 {
                cancel(message: "Code expired. Create a new code explicitly to try again.")
            } else if seconds != lastSeconds {
                lastSeconds = seconds
                window?.showCode(offeredCode, seconds: seconds)
            }
        }
    }

    func openWindow(selection requested: SetupSelection? = nil) {
        guard !isFollowing(), !setupActive(), !finishing else { return }
        if let window, window.window?.isVisible == true, requested == nil { window.present(); return }
        let selection = requested ?? preferences.localSetup
        guard let selection, selection.isValid else {
            setStatus("Set up devices on this Mac before pairing."); return
        }
        pairedInWindow = false
        let window = PairingWindow(selection: selection)
        self.window = window
        window.onOffer = { [weak self] binding, channel in self?.offer(binding: binding, channel: channel) }
        window.onBrowse = { [weak self] in self?.browse() }
        window.onJoin = { [weak self] binding, channel, session, code in
            self?.join(binding: binding, channel: channel, session: session, code: code)
        }
        window.onCancel = { [weak self] in
            guard let self else { return }
            self.cancel(message: self.pairedInWindow ? "Pair saved · Following disabled" :
                "Cancelled. Previous selection retained. Check both Macs before retrying; forget only a newly saved pair there if needed.")
        }
        window.setBusy(busy)
        window.present()
    }

    func loadSaved(select: Bool = false, completion: ((Bool) -> Void)? = nil) {
        guard !busy, !isFollowing(), !setupActive(), !finishing, let saved = preferences.profile else { completion?(false); return }
        guard PairingValidation.profile(saved, store: helper.store) else {
            setStatus("Saved pair is unavailable. Use Connection Options to change Mac or forget the pair."); completion?(false); return
        }
        do {
            try run(.profile(.load, profile: saved), message: "Loading saved pair…", failure: { completion?(false) }) { [weak self] event in
                guard let self, case .profile(let profile) = event, profile.profile == saved else {
                    self?.setStatus("Saved pair validation failed. No configuration was changed."); completion?(false); return
                }
                self.profile = profile
                if select { self.preferences.selectSaved(profile) }
                self.discovery.advertisePair(profile)
                self.setStatus("Pair saved · Click Connect on both Macs")
                completion?(true)
            }
        } catch { setStatus("Could not load saved pair. Retry Connect; no configuration was changed."); completion?(false) }
    }

    private var nextLookup: TimeInterval = 0
    private var preparedEndpoint: String?

    // The child immediately uses the last saved endpoint. While it is looking
    // for the peer, Bonjour can update the dial address without restarting it.
    func refreshPeerAddress() {
        let now = ProcessInfo.processInfo.systemUptime
        guard now >= nextLookup, !busy, isFollowing(), !finishing,
              preferences.usesPair, let profile, profile.profile == preferences.profile else { return }
        nextLookup = now + 4
        let token = nextGeneration()
        resolving = true
        discovery.resolvePeer(profile) { [weak self] result in
            guard let self, self.generation.accepts(token), !self.finishing else { return }
            self.resolving = false
            guard self.isFollowing(), case .success(let endpoint) = result,
                  self.preparedEndpoint != endpoint else { return }
            do {
                try self.run(.profile(.prepare, profile: profile.profile, endpoint: endpoint),
                             message: "Refreshing saved peer address…") { [weak self] event in
                    if case .prepared(let config) = event, config == profile.config {
                        self?.preparedEndpoint = endpoint
                    }
                }
            } catch { self.setStatus("Waiting to refresh saved peer address…") }
        }
    }

    func forget() {
        guard !busy, !isFollowing(), !setupActive(), !finishing, let saved = preferences.profile else { return }
        guard PairingValidation.profile(saved, store: helper.store) else {
            setStatus("Saved pair locator is invalid. No files were removed."); return
        }
        NSApp.activate(ignoringOtherApps: true)
        let alert = NSAlert()
        alert.messageText = "Forget the saved pair on this Mac?"
        alert.informativeText = "This removes only this Mac's managed pairing credentials. The other Mac must be forgotten separately. A previous configuration, if available, is retained but never enabled."
        alert.addButton(withTitle: "Forget Pair")
        alert.addButton(withTitle: "Cancel")
        guard alert.runModal() == .alertFirstButtonReturn else { return }
        do {
            try run(.profile(.forget, profile: saved), message: "Forgetting saved pair…") { [weak self] event in
                guard let self, case .forgotten = event else { return }
                let removeLogin = self.preferences.loginPairSelected
                self.preferences.forget()
                if removeLogin { self.onRemoveLoginPair?() }
                self.profile = nil
                self.discovery.stopPair()
                self.setStatus("Pair forgotten locally · Following disabled")
            }
        } catch { setStatus("Could not forget saved pair. Previous selection was retained; retry explicitly.") }
    }

    func cancelConnection() { cancel(message: "Paused · Pair saved") }

    func followingWillStart() {
        nextLookup = 0
        preparedEndpoint = nil
        cancel(message: "Connecting · Pause before changing Mac.")
        window?.close()
    }

    func followingDidStop(_ message: String) { cancel(message: message) }

    func shutdown() {
        finishing = true
        cancel(message: "Stopping pairing…")
        discovery.stopAll()
    }

    private func browse() {
        guard !busy, !isFollowing(), !setupActive(), !finishing else { return }
        _ = nextGeneration()
        window?.clearCode()
        window?.setOffers([])
        window?.setDiscovering(true)
        discovery.browseOffers()
    }

    private func offer(binding: URL, channel: Int) {
        guard !busy, !isFollowing(), !setupActive(), !finishing else { return }
        do {
            discovery.cancelDiscovery()
            window?.setDiscovering(false)
            window?.clearCode()
            try run(.offer(binding: binding, channel: channel), message: "Creating a temporary code…", success: accept)
        } catch { setStatus("Could not create code. Use Set Up Devices to verify this Mac's devices, then retry explicitly.") }
    }

    private func join(binding: URL, channel: Int, session: String, code: String) {
        guard !busy, !isFollowing(), !setupActive(), !finishing else { return }
        let token = nextGeneration()
        resolving = true
        window?.setDiscovering(false)
        setStatus("Resolving the selected offer…")
        changed()
        discovery.resolveOffer(session) { [weak self] result in
            guard let self, self.generation.accepts(token), !self.finishing else { return }
            self.resolving = false
            switch result {
            case .failure:
                self.setStatus("Offer unavailable or no IPv4 address. Find offers again, then create a fresh code if needed.")
            case .success(let endpoint):
                do {
                    try self.run(.join(binding: binding, channel: channel, endpoint: endpoint, session: session, code: code),
                                 message: "Authenticating the temporary code…", success: self.accept)
                } catch { self.setStatus("Could not join. Check the code and use Set Up Devices if needed; no automatic retry was made.") }
            }
            self.changed()
        }
    }

    private func accept(_ event: PairingEvent) {
        guard case .paired(let profile) = event else { return }
        pairedInWindow = true
        let removeLogin = preferences.loginPairSelected && preferences.profile != profile.profile
        preferences.remember(profile)
        if removeLogin { onRemoveLoginPair?() }
        self.profile = profile
        discovery.advertisePair(profile)
        setStatus("Pair saved · Connecting…")
        // Pairing buttons explicitly authorize this handoff. Launch/load never do.
        window?.close()
        onPaired?()
    }

    private func run(_ command: PairingCommand, message: String, failure: (() -> Void)? = nil, success: @escaping (PairingEvent) -> Void) throws {
        guard !busy, (!isFollowing() || command.operation == .prepare), !setupActive(), !finishing else { throw PairingError.busy }
        let token = nextGeneration()
        helper.onEvent = { [weak self] event in
            guard let self, self.generation.accepts(token), !self.finishing else { return }
            if case .offer(let session, let code, let port, let seconds) = event {
                self.offeredCode = code
                self.expiry = Date().addingTimeInterval(Double(seconds))
                self.lastSeconds = seconds
                self.discovery.advertiseOffer(session: session, port: port)
                self.window?.showCode(code, seconds: seconds)
            } else if case .progress = event {
                self.window?.showStatus("Authenticating and confirming the pair…")
            }
        }
        helper.onCompletion = { [weak self] result in
            guard let self, self.generation.accepts(token), !self.finishing else { return }
            self.expiry = nil
            self.offeredCode = nil
            self.discovery.stopOffer()
            self.window?.clearCode()
            switch result {
            case .success(let event): success(event)
            case .failure:
                self.setStatus("Operation did not complete. Previous selection was retained. Check both Macs: if only the new pair succeeded there, forget that new pair there before creating a fresh code. No automatic retry was made.")
                failure?()
            }
            self.changed()
        }
        try helper.start(command)
        setStatus(message)
        changed()
    }

    private func cancel(message: String) {
        _ = nextGeneration()
        resolving = false
        expiry = nil
        offeredCode = nil
        lastSeconds = nil
        discovery.cancelDiscovery()
        discovery.stopOffer()
        helper.cancel()
        window?.setDiscovering(false)
        window?.clearCode()
        setStatus(message)
        changed()
    }

    @discardableResult private func nextGeneration() -> UInt64 { generation.begin() }
    private func setStatus(_ message: String) { status = message; window?.showStatus(message); changed() }
    private func changed() { window?.setBusy(busy); onChange?() }
}
