import Foundation

public struct SetupSelection: Codable, Equatable {
    public let binding: URL
    public let channel: Int
    public let keyboardLabel: String
    public let mouseLabel: String

    public init(binding: URL, channel: Int, keyboardLabel: String, mouseLabel: String) {
        self.binding = binding.standardizedFileURL
        self.channel = channel
        self.keyboardLabel = keyboardLabel
        self.mouseLabel = mouseLabel
    }

    public var summary: String { "\(keyboardLabel) · \(mouseLabel) · Mouse channel \(channel)" }

    // Validate the actual local binding, not only its persisted locator. Never read peer keys.
    public var isValid: Bool {
        guard (1...3).contains(channel), binding.isFileURL, binding.path.hasPrefix("/"),
              Self.safeLabel(keyboardLabel), Self.safeLabel(mouseLabel),
              let data = Self.read(binding), let config = try? JSONDecoder().decode(Binding.self, from: data) else { return false }
        return config.valid
    }

    public static func fromLegacyConfig(_ url: URL) -> Self? {
        guard let selection = PairingLocalSelection.fromConfig(url) else { return nil }
        let result = Self(binding: selection.binding, channel: selection.channel,
                          keyboardLabel: "Keychron keyboard", mouseLabel: "Logitech mouse")
        return result.isValid ? result : nil
    }

    private static func safeLabel(_ value: String) -> Bool {
        !value.isEmpty && value.utf8.count <= 160 && !value.contains("/") && !value.contains("\\") &&
            PairingValidation.label(value) == value
    }

    private static func read(_ url: URL) -> Data? {
        guard let file = try? FileHandle(forReadingFrom: url) else { return nil }
        defer { try? file.close() }
        guard let data = try? file.read(upToCount: 65537), data.count <= 65536 else { return nil }
        return data
    }

    private struct Selector: Decodable {
        let vendor_id: Int
        let product_id: Int
        let transport: String
        let usage_page: Int
        let usage: Int
        let path: String?
        let serial: String?
        func valid(vendor: Int, usage expectedUsage: Int) -> Bool {
            let identities = [path, serial].compactMap { $0 }
            return vendor_id == vendor && (0...65535).contains(product_id) && transport == "bluetooth" &&
                usage_page == 1 && usage == expectedUsage &&
                identities.allSatisfy { !$0.contains("\0") } &&
                identities.contains { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
        }
    }
    private struct Keyboard: Decodable { let logical_id: String; let selector: Selector }
    private struct Mouse: Decodable {
        let logical_id: String; let selector: Selector
        let device_index: Int; let report_id: Int; let expected_unit_id: String
    }
    private struct Destination: Decodable { let keyboard_profile: Int; let mouse_channel: Int }
    private struct Binding: Decodable {
        let version: Int; let group: String; let local_host: String
        let keyboard: Keyboard; let mouse: Mouse; let destinations: [String: Destination]
        var valid: Bool {
            version == 1 && [group, local_host, keyboard.logical_id, mouse.logical_id].allSatisfy {
                !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            } && keyboard.selector.valid(vendor: 0x3434, usage: 6) &&
                mouse.selector.valid(vendor: 0x046d, usage: 2) && mouse.device_index == 255 &&
                [16, 17].contains(mouse.report_id) && mouse.expected_unit_id.utf8.count == 8 &&
                mouse.expected_unit_id.utf8.allSatisfy { (48...57).contains($0) || (65...70).contains($0) || (97...102).contains($0) } &&
                mouse.expected_unit_id != "00000000" && destinations.allSatisfy {
                    !$0.key.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty &&
                        (1...3).contains($0.value.keyboard_profile) && (1...3).contains($0.value.mouse_channel)
                }
        }
    }
}
