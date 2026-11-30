import Foundation
import MenuBarCore
import Darwin

struct PairingOffer {
    let session: String
    let label: String
}

// Bonjour supplies addresses, never trust. Rust authenticates the selected peer after resolution.
final class PairingDiscovery: NSObject, NetServiceBrowserDelegate, NetServiceDelegate {
    var onOffers: (([PairingOffer]) -> Void)?
    var onStatus: ((String) -> Void)?
    private var browser: NetServiceBrowser?
    private var services: [String: NetService] = [:]
    private var labels: [String: String] = [:]
    private var resolver: NetService?
    private var resolution: ((Result<String, Error>) -> Void)?
    private var expectedPort: Int?
    private var peer: PairingProfile?
    private var timeout: Timer?
    private var offerAdvertisement: NetService?
    private var advertisedProfile: PairingProfile?
    private var publishRetry: Timer?
    private var pairAdvertisement: NetService?

    func browseOffers() {
        cancelDiscovery()
        let browser = NetServiceBrowser()
        self.browser = browser
        browser.delegate = self
        browser.searchForServices(ofType: "_sloppypair._tcp.", inDomain: "local.")
        scheduleTimeout(seconds: 20) { [weak self] in
            guard let self else { return }
            self.browser?.delegate = nil
            self.browser?.stop()
            self.browser = nil
            for service in self.services.values { service.stopMonitoring() }
            if self.services.isEmpty {
                self.onStatus?("No pairing offers found. Create a code on the other Mac, then retry discovery.")
            } else {
                self.onStatus?("Choose an offer and enter its code. Use Find Offers to refresh the list.")
            }
        }
    }

    func resolveOffer(_ session: String, completion: @escaping (Result<String, Error>) -> Void) {
        guard let service = services[session], PairingValidation.identifier(session) else {
            completion(.failure(PairingError.invalidOutput)); return
        }
        resolve(service, port: nil, completion: completion)
    }

    func resolvePeer(_ profile: PairingProfile, completion: @escaping (Result<String, Error>) -> Void) {
        cancelDiscovery()
        peer = profile
        resolution = completion
        expectedPort = profile.peerPort
        let browser = NetServiceBrowser()
        self.browser = browser
        browser.delegate = self
        browser.searchForServices(ofType: "_sloppymouse._tcp.", inDomain: "local.")
        scheduleTimeout(seconds: 12) { [weak self] in self?.finishResolution(.failure(PairingError.helperFailed)) }
    }

    func advertiseOffer(session: String, port: Int) {
        stopOffer()
        guard PairingValidation.identifier(session), (1...65535).contains(port) else { return }
        let service = NetService(domain: "local.", type: "_sloppypair._tcp.", name: session, port: Int32(port))
        service.delegate = self
        let name = PairingValidation.label(Host.current().localizedName ?? "Mac")
        if let label = name.data(using: .utf8) {
            service.setTXTRecord(NetService.data(fromTXTRecord: ["label": label]))
        }
        offerAdvertisement = service
        // No .listenForConnections: the owned Rust helper owns the actual listener.
        service.publish(options: [.noAutoRename])
    }

    func advertisePair(_ profile: PairingProfile) {
        if advertisedProfile == profile && pairAdvertisement != nil { return }
        stopPair()
        advertisedProfile = profile
        let service = NetService(domain: "local.", type: "_sloppymouse._tcp.",
                                 name: profile.localService, port: Int32(profile.localPort))
        service.delegate = self
        pairAdvertisement = service
        // This is discovery only; it does not claim that Following is enabled or ready.
        service.publish(options: [.noAutoRename])
    }

    func stopOffer() {
        offerAdvertisement?.delegate = nil
        offerAdvertisement?.stop()
        offerAdvertisement = nil
    }

    func stopPair() {
        advertisedProfile = nil
        publishRetry?.invalidate()
        publishRetry = nil
        pairAdvertisement?.delegate = nil
        pairAdvertisement?.stop()
        pairAdvertisement = nil
    }

    func cancelDiscovery() {
        timeout?.invalidate()
        timeout = nil
        browser?.delegate = nil
        browser?.stop()
        browser = nil
        resolver?.delegate = nil
        resolver?.stop()
        resolver = nil
        for service in services.values { service.delegate = nil; service.stopMonitoring(); service.stop() }
        services.removeAll()
        labels.removeAll()
        resolution = nil
        expectedPort = nil
        peer = nil
    }

    func stopAll() { cancelDiscovery(); stopOffer(); stopPair() }

    func netServiceBrowser(_ browser: NetServiceBrowser, didFind service: NetService, moreComing: Bool) {
        guard browser === self.browser, PairingValidation.identifier(service.name) else { return }
        if let peer {
            guard service.name == peer.peerService, resolver == nil else { return }
            guard let completion = resolution else { return }
            resolve(service, port: peer.peerPort, completion: completion)
        } else {
            guard services.count < 32, services[service.name] == nil else { return }
            services[service.name] = service
            service.delegate = self
            service.startMonitoring()
            publishOffers()
        }
    }

    func netServiceBrowser(_ browser: NetServiceBrowser, didRemove service: NetService, moreComing: Bool) {
        guard browser === self.browser, peer == nil else { return }
        if services[service.name] === service {
            service.delegate = nil
            service.stopMonitoring()
            services.removeValue(forKey: service.name)
            labels.removeValue(forKey: service.name)
            publishOffers()
        }
    }

    func netService(_ sender: NetService, didUpdateTXTRecord data: Data) {
        guard services[sender.name] === sender, data.count <= 1024 else { return }
        let values = NetService.dictionary(fromTXTRecord: data)
        guard let bytes = values["label"], bytes.count <= 160, let raw = String(data: bytes, encoding: .utf8) else { return }
        let label = PairingValidation.label(raw)
        if !label.isEmpty { labels[sender.name] = label; publishOffers() }
    }

    func netServiceBrowser(_ browser: NetServiceBrowser, didNotSearch errorDict: [String: NSNumber]) {
        guard browser === self.browser else { return }
        if resolution != nil { finishResolution(.failure(PairingError.helperFailed)) }
        else {
            cancelDiscovery()
            onStatus?("Local discovery is unavailable. Check Local Network permission and retry.")
        }
    }

    func netService(_ sender: NetService, didNotPublish errorDict: [String: NSNumber]) {
        guard sender === offerAdvertisement || sender === pairAdvertisement else { return }
        onStatus?("Local advertisement failed. Check Local Network permission or another running copy.")
        if sender === offerAdvertisement { stopOffer() }
        if sender === pairAdvertisement, let profile = advertisedProfile {
            stopPair()
            let retry = Timer(timeInterval: 5, repeats: false) { [weak self] _ in self?.advertisePair(profile) }
            publishRetry = retry
            RunLoop.main.add(retry, forMode: .common)
        }
    }

    func netServiceDidResolveAddress(_ sender: NetService) {
        guard sender === resolver else { return }
        guard (1...65535).contains(sender.port), expectedPort == nil || sender.port == expectedPort else {
            finishResolution(.failure(PairingError.invalidOutput)); return
        }
        for data in sender.addresses ?? [] {
            guard data.count >= MemoryLayout<sockaddr_in>.size else { continue }
            var address = data.withUnsafeBytes { $0.loadUnaligned(as: sockaddr_in.self) }
            guard Int32(address.sin_family) == AF_INET else { continue }
            let port = Int(UInt16(bigEndian: address.sin_port))
            guard port == sender.port else { continue }
            var buffer = [CChar](repeating: 0, count: Int(INET_ADDRSTRLEN))
            guard inet_ntop(AF_INET, &address.sin_addr, &buffer, socklen_t(buffer.count)) != nil else { continue }
            let endpoint = "\(String(cString: buffer)):\(port)"
            if PairingValidation.endpoint(endpoint) { finishResolution(.success(endpoint)); return }
        }
        finishResolution(.failure(PairingError.invalidOutput))
    }

    func netService(_ sender: NetService, didNotResolve errorDict: [String: NSNumber]) {
        guard sender === resolver else { return }
        finishResolution(.failure(PairingError.helperFailed))
    }

    private func resolve(_ service: NetService, port: Int?, completion: @escaping (Result<String, Error>) -> Void) {
        resolver?.delegate = nil
        resolver?.stop()
        resolver = service
        expectedPort = port
        resolution = completion
        service.delegate = self
        service.resolve(withTimeout: 10)
        scheduleTimeout(seconds: 12) { [weak self] in self?.finishResolution(.failure(PairingError.helperFailed)) }
    }

    private func finishResolution(_ result: Result<String, Error>) {
        let completion = resolution
        resolution = nil
        if peer != nil {
            cancelDiscovery()
        } else {
            timeout?.invalidate()
            timeout = nil
            resolver?.delegate = nil
            resolver?.stop()
            resolver = nil
            expectedPort = nil
        }
        completion?(result)
    }

    private func publishOffers() {
        // Friendly TXT labels are bounded display hints, never trusted identifiers.
        onOffers?(services.keys.sorted().map {
            PairingOffer(session: $0, label: "\(labels[$0] ?? "Mac") · \($0.prefix(8))")
        })
    }

    private func scheduleTimeout(seconds: TimeInterval, action: @escaping () -> Void) {
        timeout?.invalidate()
        let timer = Timer(timeInterval: seconds, repeats: false) { _ in action() }
        timeout = timer
        RunLoop.main.add(timer, forMode: .common)
    }
}
