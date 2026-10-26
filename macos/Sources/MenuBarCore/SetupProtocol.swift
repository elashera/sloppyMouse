import Foundation
import CoreFoundation

public struct SetupDevice: Codable, Equatable {
    public let path: String
    public let label: String
}

public enum SetupCommand {
    case discover
    case bind(keyboard: SetupDevice, mouse: SetupDevice)

    public func encoded() throws -> Data {
        var fields: [String: Any] = ["version": 1]
        switch self {
        case .discover: fields["action"] = "discover"
        case .bind(let keyboard, let mouse):
            guard Self.validPath(keyboard.path), Self.validPath(mouse.path) else { throw PairingError.invalidCommand }
            fields["action"] = "bind"
            fields["keyboard_path"] = keyboard.path
            fields["mouse_path"] = mouse.path
        }
        var bytes = try JSONSerialization.data(withJSONObject: fields, options: [.sortedKeys])
        guard bytes.count <= 16384 else { throw PairingError.invalidCommand }
        bytes.append(10)
        return bytes
    }

    static func validPath(_ value: String) -> Bool {
        !value.isEmpty && value.utf8.count <= 4096 &&
            !value.unicodeScalars.contains { CharacterSet.controlCharacters.contains($0) }
    }
}

public enum SetupEvent: Equatable {
    case devices(keyboards: [SetupDevice], mice: [SetupDevice])
    case ready(binding: URL, channel: Int)
    case failed
}

// One complete event, EOF and successful exit are all necessary before adoption.
public struct SetupEventStream {
    public private(set) var invalid = false
    private var bytes = Data()
    private let store: URL
    public init(store: URL) { self.store = store.standardizedFileURL }

    public mutating func consume(_ chunk: Data) {
        guard !invalid, bytes.count + chunk.count <= 65536 else { invalid = true; bytes.removeAll(); return }
        bytes.append(chunk)
    }

    public func finish(command: SetupCommand, exitCode: Int32) throws -> SetupEvent {
        guard !invalid, exitCode == 0, bytes.last == 10,
              bytes.dropLast().firstIndex(of: 10) == nil,
              let object = try? JSONSerialization.jsonObject(with: bytes.dropLast()) as? [String: Any],
              let state = object["state"] as? String else { throw PairingError.helperFailed }
        switch (command, state) {
        case (.discover, "devices"):
            guard Set(object.keys) == ["state", "keyboards", "mice"],
                  let keyboards = devices(object["keyboards"]), let mice = devices(object["mice"]) else {
                throw PairingError.invalidOutput
            }
            return .devices(keyboards: keyboards, mice: mice)
        case (.bind, "local_ready"):
            guard Set(object.keys) == ["state", "binding", "channel"],
                  let path = object["binding"] as? String, SetupCommand.validPath(path), path.hasPrefix("/"),
                  let channel = object["channel"] as? NSNumber,
                  CFGetTypeID(channel) != CFBooleanGetTypeID(),
                  channel.doubleValue == Double(channel.intValue), (1...3).contains(channel.intValue) else {
                throw PairingError.invalidOutput
            }
            let binding = URL(fileURLWithPath: path)
            let directory = binding.deletingLastPathComponent()
            guard binding == binding.standardizedFileURL,
                  binding.lastPathComponent == "binding.json",
                  directory.deletingLastPathComponent() == store,
                  PairingValidation.identifier(directory.lastPathComponent) else { throw PairingError.invalidOutput }
            return .ready(binding: binding, channel: channel.intValue)
        default: throw PairingError.helperFailed
        }
    }

    private func devices(_ object: Any?) -> [SetupDevice]? {
        guard let items = object as? [[String: Any]], items.count <= 128 else { return nil }
        var result: [SetupDevice] = []
        var paths = Set<String>()
        for item in items {
            guard Set(item.keys) == ["path", "label"], let path = item["path"] as? String,
                  SetupCommand.validPath(path), paths.insert(path).inserted,
                  let label = item["label"] as? String, !label.isEmpty, label.utf8.count <= 160,
                  !label.contains("/"), !label.contains("\\"),
                  PairingValidation.label(label) == label else { return nil }
            result.append(SetupDevice(path: path, label: label))
        }
        return result
    }
}
