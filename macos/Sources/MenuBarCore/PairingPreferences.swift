import Foundation

// Preferences contain locators only. Credentials remain in Rust's private managed profile.
public final class PairingPreferences {
    private let defaults: UserDefaults
    public init(defaults: UserDefaults = .standard) { self.defaults = defaults }

    public var profile: URL? { defaults.string(forKey: "pairedProfile").map { URL(fileURLWithPath: $0) } }
    public var usesPair: Bool { defaults.bool(forKey: "pairedProfileSelected") && profile != nil }
    public var config: URL? { defaults.string(forKey: "agentConfig").map { URL(fileURLWithPath: $0) } }

    public func remember(_ profile: PairingProfile) {
        // Selection flags may be stale after relaunch. Classify paths, not the flag.
        let previousProfile = self.profile
        if let fallback = manualConfig,
           inside(fallback, profile: previousProfile) || inside(fallback, profile: profile.profile) {
            defaults.removeObject(forKey: "manualAgentConfig")
        }
        if let config, !inside(config, profile: previousProfile), !inside(config, profile: profile.profile) {
            defaults.set(config.standardizedFileURL.path, forKey: "manualAgentConfig")
        }
        defaults.set(profile.profile.path, forKey: "pairedProfile")
        defaults.set(profile.config.path, forKey: "agentConfig")
        defaults.set(true, forKey: "pairedProfileSelected")
    }

    public func selectManual(_ config: URL) {
        let selected = config.standardizedFileURL
        if let profile, inside(selected, profile: profile) {
            // Picking the pair's own agent.json keeps paired mode and its genuine manual fallback.
            // Other internal JSON files are not manual agent configurations.
            if selected.path == profile.standardizedFileURL.appendingPathComponent("agent.json").path {
                defaults.set(selected.path, forKey: "agentConfig")
                defaults.set(true, forKey: "pairedProfileSelected")
            }
            return
        }
        defaults.set(selected.path, forKey: "agentConfig")
        defaults.set(selected.path, forKey: "manualAgentConfig")
        defaults.set(false, forKey: "pairedProfileSelected")
    }

    public func selectSaved(_ profile: PairingProfile) { remember(profile) }

    public func forget() {
        let removedProfile = profile
        let selectedInside = config.map { inside($0, profile: removedProfile) } ?? false
        var fallback = manualConfig
        if let value = fallback, inside(value, profile: removedProfile) {
            defaults.removeObject(forKey: "manualAgentConfig")
            fallback = nil
        }
        // Never leave a locator to a deleted profile, even when pairedProfileSelected was false.
        if selectedInside || config == nil {
            if let fallback {
                defaults.set(fallback.standardizedFileURL.path, forKey: "agentConfig")
            } else {
                defaults.removeObject(forKey: "agentConfig")
            }
        }
        defaults.removeObject(forKey: "pairedProfile")
        defaults.removeObject(forKey: "pairedProfileSelected")
    }

    private var manualConfig: URL? {
        defaults.string(forKey: "manualAgentConfig").map { URL(fileURLWithPath: $0) }
    }

    private func inside(_ url: URL, profile: URL?) -> Bool {
        guard let profile else { return false }
        let root = profile.standardizedFileURL.pathComponents
        let path = url.standardizedFileURL.pathComponents
        return path.count >= root.count && path.prefix(root.count).elementsEqual(root)
    }

}

public struct PairingLocalSelection {
    public let binding: URL
    public let channel: Int

    // Decode only the two non-secret local setup fields; never open the referenced key.
    public static func fromConfig(_ config: URL) -> Self? {
        struct Fields: Decodable { let binding: String; let local_channel: Int }
        guard let handle = try? FileHandle(forReadingFrom: config) else { return nil }
        defer { try? handle.close() }
        guard let bytes = try? handle.read(upToCount: 65537), bytes.count <= 65536,
              let fields = try? JSONDecoder().decode(Fields.self, from: bytes),
              !fields.binding.isEmpty, fields.binding.utf8.count <= 4096,
              (1...3).contains(fields.local_channel) else { return nil }
        let binding = URL(fileURLWithPath: fields.binding, relativeTo: config.deletingLastPathComponent()).standardizedFileURL
        return Self(binding: binding, channel: fields.local_channel)
    }
}
