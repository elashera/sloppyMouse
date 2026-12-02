import Foundation
import CoreFoundation

public enum PairingError: Error {
    case invalidCommand, invalidOutput, busy, helperFailed, cancelled
}

public enum PairingOperation: String {
    case offer, join, load, prepare, forget
}

public struct PairingCommand {
    public let operation: PairingOperation
    private let fields: [String: Any]

    private init(_ operation: PairingOperation, _ fields: [String: Any]) {
        self.operation = operation
        self.fields = fields
    }

    public static func offer(binding: URL, channel: Int, port: Int = 24873) throws -> Self {
        try validate(binding: binding, channel: channel, port: port)
        return Self(.offer, ["binding": binding.path, "channel": channel, "port": port])
    }

    public static func join(binding: URL, channel: Int, endpoint: String, session: String, code: String,
                            port: Int = 24873) throws -> Self {
        try validate(binding: binding, channel: channel, port: port)
        guard PairingValidation.endpoint(endpoint), PairingValidation.identifier(session),
              code.utf8.count == 8, code.utf8.allSatisfy({ (48...57).contains($0) }) else {
            throw PairingError.invalidCommand
        }
        return Self(.join, ["binding": binding.path, "channel": channel, "port": port,
                            "endpoint": endpoint, "session": session, "code": code])
    }

    public static func profile(_ operation: PairingOperation, profile: URL, endpoint: String? = nil) throws -> Self {
        guard [.load, .prepare, .forget].contains(operation), profile.isFileURL, profile.path.hasPrefix("/"),
              (operation == .prepare) == (endpoint != nil), endpoint.map(PairingValidation.endpoint) ?? true else {
            throw PairingError.invalidCommand
        }
        var fields: [String: Any] = ["profile": profile.path]
        if let endpoint { fields["endpoint"] = endpoint }
        return Self(operation, fields)
    }

    public func encoded() throws -> Data {
        var object = fields
        object["version"] = 1
        object["action"] = operation.rawValue
        var bytes = try JSONSerialization.data(withJSONObject: object, options: [.sortedKeys])
        guard bytes.count <= 8192 else { throw PairingError.invalidCommand }
        bytes.append(10)
        return bytes
    }

    private static func validate(binding: URL, channel: Int, port: Int) throws {
        guard binding.isFileURL, binding.path.hasPrefix("/"), binding.path.utf8.count <= 4096,
              (1...3).contains(channel), (1...65535).contains(port) else { throw PairingError.invalidCommand }
    }
}

public enum PairingValidation {
    public static func identifier(_ value: String) -> Bool {
        value.utf8.count == 32 && value.utf8.allSatisfy { (48...57).contains($0) || (97...102).contains($0) }
    }

    public static func endpoint(_ value: String) -> Bool {
        let parts = value.split(separator: ":", omittingEmptySubsequences: false)
        guard parts.count == 2, let port = Int(parts[1]), (1...65535).contains(port),
              parts[1].allSatisfy({ $0.isASCII && $0.isNumber }) else { return false }
        let octets = parts[0].split(separator: ".", omittingEmptySubsequences: false)
        guard octets.count == 4, octets.allSatisfy({ part in
            !part.isEmpty && part.count <= 3 && part.utf8.allSatisfy({ (48...57).contains($0) }) &&
                UInt8(part) != nil && (part.count == 1 || part.first != "0")
        }), let first = UInt8(octets[0]) else { return false }
        // Reject wildcard, multicast and broadcast discovery answers.
        return first != 0 && first < 224 && parts[0] != "255.255.255.255"
    }

    /// First valid IPv4 `a.b.c.d:port` among resolved sockaddr values whose port matches `port`.
    public static func ipv4Endpoint(addresses: [Data], port: Int) -> String? {
        for data in addresses {
            guard data.count >= MemoryLayout<sockaddr_in>.size else { continue }
            var address = data.withUnsafeBytes { $0.loadUnaligned(as: sockaddr_in.self) }
            guard Int32(address.sin_family) == AF_INET, Int(UInt16(bigEndian: address.sin_port)) == port else { continue }
            var buffer = [CChar](repeating: 0, count: Int(INET_ADDRSTRLEN))
            guard inet_ntop(AF_INET, &address.sin_addr, &buffer, socklen_t(buffer.count)) != nil else { continue }
            let endpoint = "\(String(cString: buffer)):\(port)"
            if self.endpoint(endpoint) { return endpoint }
        }
        return nil
    }

    public static func profile(_ url: URL, store: URL) -> Bool {
        url.isFileURL && url.path.hasPrefix("/") && url == url.standardizedFileURL &&
            url.deletingLastPathComponent().standardizedFileURL == store.standardizedFileURL &&
            identifier(url.lastPathComponent)
    }

    public static func label(_ value: String) -> String {
        var label = String(String.UnicodeScalarView(value.unicodeScalars.filter {
            !CharacterSet.controlCharacters.contains($0)
        }.prefix(80)))
        while label.utf8.count > 160 { label.removeLast() }
        return label
    }
}

public struct PairingProfile: Equatable {
    public let profile: URL
    public let config: URL
    public let localService: String
    public let peerService: String
    public let localPort: Int
    public let peerPort: Int
    public let peerHost: String
}

public enum PairingEvent: Equatable {
    case offer(session: String, code: String, port: Int, expiresIn: Int)
    case progress
    case paired(PairingProfile)
    case profile(PairingProfile)
    case prepared(URL)
    case forgotten
    case failed
}

// Untrusted helper output is bounded before JSON parsing. Never echo helper diagnostics or secrets.
public struct PairingEventStream {
    public private(set) var invalid = false
    private var pending = Data()
    private var count = 0
    private let store: URL

    public init(store: URL) { self.store = store.standardizedFileURL }

    public mutating func consume(_ bytes: Data) -> [PairingEvent] {
        guard !invalid else { return [] }
        guard bytes.count <= 65536 else { reject(); return [] }
        pending.append(bytes)
        var events: [PairingEvent] = []
        while let newline = pending.firstIndex(of: 10) {
            let line = pending.prefix(upTo: newline)
            guard line.count <= 16384, count < 64,
                  let object = try? JSONSerialization.jsonObject(with: line) as? [String: Any],
                  let event = parse(object) else {
                reject()
                return []
            }
            pending.removeSubrange(...newline)
            count += 1
            events.append(event)
        }
        if pending.count > 16384 { reject(); return [] }
        return events
    }

    public mutating func finish() -> Bool {
        if !pending.isEmpty { reject() }
        return !invalid
    }

    private mutating func reject() { invalid = true; pending.removeAll() }

    private func parse(_ object: [String: Any]) -> PairingEvent? {
        guard let kind = object["state"] as? String else { return nil }
        func exact(_ fields: [String]) -> Bool { Set(object.keys) == Set(["state"] + fields) }
        func string(_ key: String, limit: Int = 4096) -> String? {
            guard let value = object[key] as? String, !value.isEmpty, value.utf8.count <= limit,
                  !value.unicodeScalars.contains(where: { CharacterSet.controlCharacters.contains($0) }) else { return nil }
            return value
        }
        func integer(_ key: String, range: ClosedRange<Int>) -> Int? {
            guard let number = object[key] as? NSNumber, CFGetTypeID(number) != CFBooleanGetTypeID(),
                  number.doubleValue == Double(number.intValue), range.contains(number.intValue) else { return nil }
            return number.intValue
        }
        func profile() -> PairingProfile? {
            guard let path = string("profile"), path.hasPrefix("/"),
                  let configPath = string("config"), configPath.hasPrefix("/"),
                  let local = string("local_service", limit: 32), PairingValidation.identifier(local),
                  let peer = string("peer_service", limit: 32), PairingValidation.identifier(peer), local != peer,
                  let localPort = integer("local_port", range: 1...65535),
                  let peerPort = integer("peer_port", range: 1...65535),
                  let host = string("peer_host", limit: 128) else { return nil }
            let directory = URL(fileURLWithPath: path), config = URL(fileURLWithPath: configPath)
            guard PairingValidation.profile(directory, store: store),
                  config == directory.appendingPathComponent("agent.json") else { return nil }
            return PairingProfile(profile: directory, config: config, localService: local, peerService: peer,
                                  localPort: localPort, peerPort: peerPort, peerHost: host)
        }
        switch kind {
        case "offer":
            guard exact(["session", "code", "port", "expires_in"]),
                  let session = string("session", limit: 32), PairingValidation.identifier(session),
                  let code = string("code", limit: 8), code.utf8.count == 8,
                  code.utf8.allSatisfy({ (48...57).contains($0) }),
                  let port = integer("port", range: 1...65535),
                  let expiry = integer("expires_in", range: 1...120) else { return nil }
            return .offer(session: session, code: code, port: port, expiresIn: expiry)
        case "progress":
            return exact(["message"]) && string("message", limit: 256) != nil ? .progress : nil
        case "paired", "profile":
            guard exact(["profile", "config", "local_service", "peer_service", "local_port", "peer_port", "peer_host"]),
                  let value = profile() else { return nil }
            return kind == "paired" ? .paired(value) : .profile(value)
        case "prepared":
            guard exact(["config"]), let path = string("config"), path.hasPrefix("/") else { return nil }
            let config = URL(fileURLWithPath: path)
            guard PairingValidation.profile(config.deletingLastPathComponent(), store: store),
                  config.lastPathComponent == "agent.json" else { return nil }
            return .prepared(config)
        case "forgotten": return exact([]) ? .forgotten : nil
        case "failed": return exact(["message"]) && string("message", limit: 256) != nil ? .failed : nil
        default: return nil
        }
    }
}

// Output is provisional until successful exit, with one terminal event of the expected type.
public struct PairingTransaction {
    public let operation: PairingOperation
    private var terminal: PairingEvent?
    public private(set) var invalid = false
    public private(set) var cancelled = false
    private var offered = false

    public init(operation: PairingOperation) { self.operation = operation }

    public mutating func receive(_ event: PairingEvent) {
        guard !cancelled, !invalid, terminal == nil else { invalid = true; return }
        switch event {
        case .progress: break
        case .offer:
            if operation != .offer || offered { invalid = true }
            offered = true
        case .paired:
            if (operation != .offer && operation != .join) || (operation == .offer && !offered) { invalid = true }
            terminal = event
        case .profile:
            if operation != .load { invalid = true }
            terminal = event
        case .prepared:
            if operation != .prepare { invalid = true }
            terminal = event
        case .forgotten:
            if operation != .forget { invalid = true }
            terminal = event
        case .failed: invalid = true
        }
    }

    public mutating func cancel() { cancelled = true; terminal = nil }

    public func finish(exitCode: Int32, streamValid: Bool) throws -> PairingEvent {
        guard !cancelled else { throw PairingError.cancelled }
        guard !invalid, streamValid, exitCode == 0, let terminal else { throw PairingError.helperFailed }
        return terminal
    }
}

// A cancelled resolver/helper may still invoke its callback. Only the current operation may commit.
public struct PairingGeneration {
    private var value: UInt64 = 0
    public init() {}
    public mutating func begin() -> UInt64 { value &+= 1; return value }
    public func accepts(_ token: UInt64) -> Bool { token == value }
}
