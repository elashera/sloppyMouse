import Foundation

// Preferences contain locators only. Credentials remain in Rust's private managed profile.
public final class PairingPreferences {
    private let defaults: UserDefaults
    public init(defaults: UserDefaults = .standard) { self.defaults = defaults }

    public static let retryIntervals = [5, 15, 30, 60]
    public var retryMinutes: Int {
        get {
            let value = defaults.integer(forKey: "peerRetryMinutes")
            return Self.retryIntervals.contains(value) ? value : 30
        }
        set {
            if Self.retryIntervals.contains(newValue) { defaults.set(newValue, forKey: "peerRetryMinutes") }
        }
    }

    public var profile: URL? { defaults.string(forKey: "pairedProfile").map { URL(fileURLWithPath: $0) } }
    public var usesPair: Bool { defaults.bool(forKey: "pairedProfileSelected") && profile != nil }
    public var config: URL? { defaults.string(forKey: "agentConfig").map { URL(fileURLWithPath: $0) } }

    public var loginPairSelected: Bool {
        usesPair && defaults.string(forKey: "loginPair") == profile?.path
    }
    public var resumeAtLogin: Bool {
        loginPairSelected && !defaults.bool(forKey: "loginPairPaused")
    }
    public func setLoginPair(_ enabled: Bool) {
        if enabled, usesPair, let profile {
            defaults.set(profile.path, forKey: "loginPair")
        } else {
            defaults.removeObject(forKey: "loginPair")
        }
        defaults.removeObject(forKey: "loginPairPaused")
    }
    public func setLoginPaused(_ paused: Bool) {
        if loginPairSelected { defaults.set(paused, forKey: "loginPairPaused") }
    }

    public var localSetup: SetupSelection? {
        let cached = cachedSetup
        if let cached, cached.isValid { return cached }
        // Older app versions retained a pre-pairing locator. Recover only from the
        // currently selected managed pair, never from an unrelated manual fallback.
        if let recovered = selectedManagedSetup(labels: cached) {
            rememberSetup(recovered)
            return recovered
        }
        if defaults.object(forKey: "localDeviceSetup") != nil { return nil }
        // Non-destructive migration: preserve the selected configuration and all credentials.
        guard let config, let migrated = SetupSelection.fromLegacyConfig(config) else { return nil }
        rememberSetup(migrated)
        return migrated
    }

    private var cachedSetup: SetupSelection? {
        defaults.data(forKey: "localDeviceSetup").flatMap { try? JSONDecoder().decode(SetupSelection.self, from: $0) }
    }

    private func selectedManagedSetup(labels: SetupSelection?) -> SetupSelection? {
        guard usesPair, let profile, let config,
              PairingValidation.identifier(profile.lastPathComponent),
              config.standardizedFileURL == profile.standardizedFileURL.appendingPathComponent("agent.json"),
              let copied = SetupSelection.fromLegacyConfig(config),
              copied.binding == profile.standardizedFileURL.appendingPathComponent("binding.json") else { return nil }
        if let labels, sameDevices(labels.binding, copied.binding) {
            let named = SetupSelection(binding: copied.binding, channel: copied.channel,
                                       keyboardLabel: labels.keyboardLabel, mouseLabel: labels.mouseLabel)
            if named.isValid { return named }
        }
        return copied
    }

    private func sameDevices(_ original: URL, _ copied: URL) -> Bool {
        if original == copied { return true }
        func identities(_ url: URL) -> (String, NSDictionary, NSDictionary)? {
            guard let file = try? FileHandle(forReadingFrom: url) else { return nil }
            defer { try? file.close() }
            guard let bytes = try? file.read(upToCount: 65537), bytes.count <= 65536,
                  let object = try? JSONSerialization.jsonObject(with: bytes) as? [String: Any],
                  let keyboard = object["keyboard"] as? [String: Any],
                  let mouse = object["mouse"] as? [String: Any],
                  let unit = mouse["expected_unit_id"] as? String,
                  let keyboardSelector = keyboard["selector"] as? NSDictionary,
                  let mouseSelector = mouse["selector"] as? NSDictionary else { return nil }
            return (unit.lowercased(), keyboardSelector, mouseSelector)
        }
        guard let before = identities(original), let after = identities(copied) else { return false }
        return before.0 == after.0 && before.1.isEqual(after.1) && before.2.isEqual(after.2)
    }

    public func rememberSetup(_ selection: SetupSelection) {
        guard selection.isValid, let data = try? JSONEncoder().encode(selection) else { return }
        defaults.set(data, forKey: "localDeviceSetup")
    }

    public func remember(_ profile: PairingProfile) {
        // Selection flags may be stale after relaunch. Classify paths, not the flag.
        let previousProfile = self.profile
        if previousProfile != profile.profile { setLoginPair(false) }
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
        // A successful pair owns a private copy; future launches must not depend on
        // the original setup/legacy file surviving outside the managed profile.
        if let managed = selectedManagedSetup(labels: cachedSetup) { rememberSetup(managed) }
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
        setLoginPair(false)
        defaults.set(selected.path, forKey: "manualAgentConfig")
        defaults.set(false, forKey: "pairedProfileSelected")
    }

    public func selectSaved(_ profile: PairingProfile) { remember(profile) }

    public func forget() {
        setLoginPair(false)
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
