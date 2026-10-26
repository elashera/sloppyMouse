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
    var isFollowing: () -> Bool = { false }
    var onChange: (() -> Void)?
    private(set) var profile: PairingProfile?
    private(set) var status: String?
    var busy: Bool { helper.active || resolving }
    var activeChild: Bool { helper.active }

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

    func openWindow() {
        guard !isFollowing(), !finishing else { return }
        if let window { window.present(); return }
        let selection = preferences.config.flatMap(PairingLocalSelection.fromConfig)
        let window = PairingWindow(selection: selection)
        self.window = window
        window.onOffer = { [weak self] binding, channel in self?.offer(binding: binding, channel: channel) }
        window.onBrowse = { [weak self] in self?.browse() }
        window.onJoin = { [weak self] binding, channel, session, code in
            self?.join(binding: binding, channel: channel, session: session, code: code)
        }
        window.onCancel = { [weak self] in self?.cancel(message: "Cancelled. Previous selection retained. Check both Macs before retrying; forget only a newly saved pair there if needed.") }
        window.setBusy(busy)
        window.present()
    }

    func loadSaved(select: Bool = false) {
        guard !busy, !isFollowing(), !finishing, let saved = preferences.profile else { return }
        guard PairingValidation.profile(saved, store: helper.store) else {
            setStatus("Saved pair is invalid. Forget it explicitly or choose a manual configuration."); return
        }
        do {
            try run(.profile(.load, profile: saved), message: "Loading saved pair…") { [weak self] event in
                guard let self, case .profile(let profile) = event, profile.profile == saved else {
                    self?.setStatus("Saved pair validation failed. No configuration was changed."); return
                }
                self.profile = profile
                if select { self.preferences.selectSaved(profile) }
                self.discovery.advertisePair(profile)
                self.setStatus("Pair saved · Following remains disabled")
            }
        } catch { setStatus("Could not load saved pair. Retry explicitly; no configuration was changed.") }
    }

    func prepareForFollowing(_ completion: @escaping (URL) -> Void) {
        guard !busy, !isFollowing(), !finishing, preferences.usesPair else { return }
        guard let profile else {
            setStatus("Saved pair is unavailable. Use Retry / Select Saved Pair, then enable explicitly."); return
        }
        let token = nextGeneration()
        resolving = true
        setStatus("Finding saved peer on this network…")
        changed()
        discovery.resolvePeer(profile) { [weak self] result in
            guard let self, self.generation.accepts(token), !self.finishing else { return }
            self.resolving = false
            switch result {
            case .failure:
                self.setStatus("Saved peer unavailable or no IPv4 address. Open the app on both Macs and retry Enable Following.")
            case .success(let endpoint):
                do {
                    try self.run(.profile(.prepare, profile: profile.profile, endpoint: endpoint),
                                 message: "Preparing saved peer address…") { [weak self] event in
                        guard let self, case .prepared(let config) = event, config == profile.config else {
                            self?.setStatus("Prepared configuration was rejected. Following remains disabled."); return
                        }
                        self.setStatus("Saved peer resolved · confirmation required")
                        completion(config)
                    }
                } catch { self.setStatus("Could not prepare saved peer. Following remains disabled; retry explicitly.") }
            }
            self.changed()
        }
    }

    func forget() {
        guard !busy, !isFollowing(), !finishing, let saved = preferences.profile else { return }
        guard PairingValidation.profile(saved, store: helper.store) else {
            setStatus("Saved pair locator is invalid. No files were removed."); return
        }
        NSApp.activate(ignoringOtherApps: true)
        let alert = NSAlert()
        alert.messageText = "Forget the saved pair on this Mac?"
        alert.informativeText = "This removes only this Mac's managed pairing credentials. The other Mac must be forgotten separately. A previous manual configuration, if available, is restored but never enabled."
        alert.addButton(withTitle: "Forget Pair")
        alert.addButton(withTitle: "Cancel")
        guard alert.runModal() == .alertFirstButtonReturn else { return }
        do {
            try run(.profile(.forget, profile: saved), message: "Forgetting saved pair…") { [weak self] event in
                guard let self, case .forgotten = event else { return }
                self.preferences.forget()
                self.profile = nil
                self.discovery.stopPair()
                self.setStatus("Pair forgotten locally · Following disabled")
            }
        } catch { setStatus("Could not forget saved pair. Previous selection was retained; retry explicitly.") }
    }

    func followingWillStart() {
        cancel(message: "Following selected. Disable Following before pairing again.")
        window?.close()
    }

    func followingDidStop(_ message: String) { setStatus(message) }

    func shutdown() {
        finishing = true
        cancel(message: "Stopping pairing…")
        discovery.stopAll()
    }

    private func browse() {
        guard !busy, !isFollowing(), !finishing else { return }
        _ = nextGeneration()
        window?.clearCode()
        window?.setOffers([])
        window?.setDiscovering(true)
        discovery.browseOffers()
    }

    private func offer(binding: URL, channel: Int) {
        guard !busy, !isFollowing(), !finishing else { return }
        do {
            discovery.cancelDiscovery()
            window?.setDiscovering(false)
            window?.clearCode()
            try run(.offer(binding: binding, channel: channel), message: "Creating a temporary code…", success: accept)
        } catch { setStatus("Could not create code. Check this Mac's binding and channel, then retry explicitly.") }
    }

    private func join(binding: URL, channel: Int, session: String, code: String) {
        guard !busy, !isFollowing(), !finishing else { return }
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
                } catch { self.setStatus("Could not join. Check the code and local binding; no automatic retry was made.") }
            }
            self.changed()
        }
    }

    private func accept(_ event: PairingEvent) {
        guard case .paired(let profile) = event else { return }
        preferences.remember(profile)
        self.profile = profile
        discovery.advertisePair(profile)
        setStatus("Pair saved. Confirm both Macs show paired before enabling Following. No following was started.")
    }

    private func run(_ command: PairingCommand, message: String, success: @escaping (PairingEvent) -> Void) throws {
        guard !busy, !isFollowing(), !finishing else { throw PairingError.busy }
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
