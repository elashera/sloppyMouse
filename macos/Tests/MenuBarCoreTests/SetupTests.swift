import XCTest
@testable import MenuBarCore

// Authored for the assistant contract. Execution is intentionally left to the user.
final class SetupTests: XCTestCase {
    private let store = URL(fileURLWithPath: "/private/setup-test/setup", isDirectory: true)
    private let identifier = String(repeating: "a", count: 32)

    private func frame(_ object: [String: Any]) throws -> Data {
        var data = try JSONSerialization.data(withJSONObject: object)
        data.append(10)
        return data
    }
    private func device(_ path: String, _ label: String) -> SetupDevice {
        SetupDevice(path: path, label: label)
    }
    private var bind: SetupCommand { .bind(keyboard: device("keyboard", "Keychron"), mouse: device("mouse", "Logitech")) }

    func testSetupPayloadIsNewlineDelimitedAndPathsAreNotArguments() throws {
        let bytes = try bind.encoded()
        XCTAssertEqual(bytes.last, 10)
        let object = try XCTUnwrap(JSONSerialization.jsonObject(with: bytes) as? [String: Any])
        XCTAssertEqual(object["version"] as? Int, 1)
        XCTAssertEqual(object["action"] as? String, "bind")
        XCTAssertEqual(object["keyboard_path"] as? String, "keyboard")
        XCTAssertEqual(object["mouse_path"] as? String, "mouse")
        let helper = SetupController(executable: URL(fileURLWithPath: "/not-launched/helper"), store: store)
        XCTAssertEqual(helper.arguments(), ["setup-ui", "--store", store.path])
        XCTAssertFalse(helper.active)
        let discovery = try XCTUnwrap(JSONSerialization.jsonObject(with: SetupCommand.discover.encoded()) as? [String: Any])
        XCTAssertEqual(Set(discovery.keys), ["version", "action"])
        XCTAssertEqual(discovery["action"] as? String, "discover")
    }

    func testDiscoveryRequiresOneCompleteEventAndSuccessfulExit() throws {
        let object: [String: Any] = ["state": "devices", "keyboards": [["path": "keyboard", "label": "Keychron"]],
                                     "mice": [["path": "mouse", "label": "Logitech"]]]
        let bytes = try frame(object)
        var stream = SetupEventStream(store: store)
        stream.consume(bytes.prefix(10))
        XCTAssertThrowsError(try stream.finish(command: .discover, exitCode: 0))
        stream.consume(bytes.dropFirst(10))
        XCTAssertEqual(try stream.finish(command: .discover, exitCode: 0),
                       .devices(keyboards: [device("keyboard", "Keychron")], mice: [device("mouse", "Logitech")]))
        XCTAssertThrowsError(try stream.finish(command: .discover, exitCode: 1))
        XCTAssertThrowsError(try stream.finish(command: bind, exitCode: 0))
        stream.consume(bytes)
        XCTAssertThrowsError(try stream.finish(command: .discover, exitCode: 0))
        stream = SetupEventStream(store: store)
        stream.consume(Data(repeating: 65, count: 65537))
        XCTAssertTrue(stream.invalid)
    }

    func testBindingRejectsForeignPathsBooleanChannelsAndUnexpectedEvents() throws {
        let path = store.appendingPathComponent(identifier).appendingPathComponent("binding.json").path
        var stream = SetupEventStream(store: store)
        stream.consume(try frame(["state": "local_ready", "binding": path, "channel": 2]))
        XCTAssertEqual(try stream.finish(command: bind, exitCode: 0), .ready(binding: URL(fileURLWithPath: path), channel: 2))
        let invalid: [[String: Any]] = [
            ["state": "local_ready", "binding": "/tmp/binding.json", "channel": 2],
            ["state": "local_ready", "binding": path, "channel": true],
            ["state": "local_ready", "binding": path, "channel": 0],
            ["state": "local_ready", "binding": path, "channel": 4],
            ["state": "local_ready", "binding": path, "channel": 2, "secret": "not accepted"],
            ["state": "failed", "message": "/private/never-display-this"]
        ]
        for object in invalid {
            stream = SetupEventStream(store: store)
            stream.consume(try frame(object))
            XCTAssertThrowsError(try stream.finish(command: bind, exitCode: 0))
        }
    }

    func testSavedSetupIsValidatedAndDoesNotReplaceExistingConfig() throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let binding = directory.appendingPathComponent("binding.json")
        func selector(_ vendor: Int, usage: Int) -> [String: Any] {
            ["vendor_id": vendor, "product_id": 1, "transport": "bluetooth", "usage_page": 1,
             "usage": usage, "path": "private-local-path"]
        }
        let config: [String: Any] = ["version": 1, "group": "test", "local_host": "local",
            "keyboard": ["logical_id": "keyboard", "selector": selector(0x3434, usage: 6)],
            "mouse": ["logical_id": "mouse", "selector": selector(0x046d, usage: 2), "device_index": 255,
                      "report_id": 17, "expected_unit_id": "12345678"], "destinations": [:]]
        try JSONSerialization.data(withJSONObject: config).write(to: binding)
        let suite = "SetupTests." + UUID().uuidString
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let old = directory.appendingPathComponent("old-agent.json")
        defaults.set(old.path, forKey: "agentConfig")
        let prefs = PairingPreferences(defaults: defaults)
        let selection = SetupSelection(binding: binding, channel: 2, keyboardLabel: "Keyboard", mouseLabel: "Mouse")
        XCTAssertTrue(selection.isValid)
        prefs.rememberSetup(selection)
        XCTAssertEqual(prefs.localSetup, selection)
        XCTAssertEqual(prefs.config, old)
        try Data("{}".utf8).write(to: binding)
        XCTAssertNil(prefs.localSetup, "A locator alone is not a valid reusable setup")
        XCTAssertEqual(prefs.config, old)
        try FileManager.default.removeItem(at: binding)
        XCTAssertNil(prefs.localSetup)
    }

    private func writeValidBinding(_ binding: URL) throws {
        func selector(_ vendor: Int, _ usage: Int) -> [String: Any] {
            ["vendor_id": vendor, "product_id": 1, "transport": "bluetooth", "usage_page": 1,
             "usage": usage, "path": "private-local-path"]
        }
        let object: [String: Any] = ["version": 1, "group": "test", "local_host": "local",
            "keyboard": ["logical_id": "keyboard", "selector": selector(0x3434, 6)],
            "mouse": ["logical_id": "mouse", "selector": selector(0x046d, 2), "device_index": 255,
                      "report_id": 17, "expected_unit_id": "12345678"], "destinations": [:]]
        try JSONSerialization.data(withJSONObject: object).write(to: binding)
    }

    func testSuccessfulPairRebasesSetupToManagedCopyAndSurvivesOriginalRemoval() throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        let managed = directory.appendingPathComponent(identifier)
        try FileManager.default.createDirectory(at: managed, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let original = directory.appendingPathComponent("original.json")
        let copied = managed.appendingPathComponent("binding.json")
        try writeValidBinding(original)
        try writeValidBinding(copied)
        let agent = managed.appendingPathComponent("agent.json")
        try JSONSerialization.data(withJSONObject: ["binding": copied.path, "local_channel": 2]).write(to: agent)
        let suite = "SetupTests." + UUID().uuidString
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let prefs = PairingPreferences(defaults: defaults)
        prefs.rememberSetup(SetupSelection(binding: original, channel: 1, keyboardLabel: "My Keychron", mouseLabel: "My Logitech"))
        let profile = PairingProfile(profile: managed, config: agent, localService: identifier,
            peerService: String(repeating: "b", count: 32), localPort: 24873, peerPort: 24873, peerHost: "peer")
        prefs.remember(profile)
        XCTAssertEqual(prefs.localSetup?.binding, copied)
        XCTAssertEqual(prefs.localSetup?.channel, 2)
        XCTAssertEqual(prefs.localSetup?.keyboardLabel, "My Keychron")
        XCTAssertEqual(prefs.localSetup?.mouseLabel, "My Logitech")
        try FileManager.default.removeItem(at: original)
        XCTAssertEqual(PairingPreferences(defaults: defaults).localSetup?.binding, copied)
        XCTAssertEqual(prefs.config, agent)
        XCTAssertTrue(prefs.usesPair)
    }

    func testOldCachedLocatorRecoversOnlyFromCurrentlySelectedManagedPair() throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        let managed = directory.appendingPathComponent(identifier)
        try FileManager.default.createDirectory(at: managed, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let original = directory.appendingPathComponent("original.json")
        let copied = managed.appendingPathComponent("binding.json")
        try writeValidBinding(original)
        try writeValidBinding(copied)
        let agent = managed.appendingPathComponent("agent.json")
        try JSONSerialization.data(withJSONObject: ["binding": copied.path, "local_channel": 3]).write(to: agent)
        let suite = "SetupTests." + UUID().uuidString
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let prefs = PairingPreferences(defaults: defaults)
        prefs.rememberSetup(SetupSelection(binding: original, channel: 1, keyboardLabel: "Keychron", mouseLabel: "Logitech"))
        defaults.set(managed.path, forKey: "pairedProfile")
        defaults.set(agent.path, forKey: "agentConfig")
        defaults.set(true, forKey: "pairedProfileSelected")
        try FileManager.default.removeItem(at: original)
        XCTAssertEqual(prefs.localSetup?.binding, copied)
        XCTAssertEqual(prefs.localSetup?.channel, 3)
        XCTAssertEqual(prefs.config, agent)
        try FileManager.default.removeItem(at: copied)
        XCTAssertNil(prefs.localSetup, "Invalid managed data must not resurrect a prior setup")
        try writeValidBinding(original)
        defaults.set(original.path, forKey: "manualAgentConfig")
        XCTAssertNil(prefs.localSetup, "A manual fallback is not a selected managed pair")
    }

    func testCancelledOrFailedPairDoesNotRebasePriorSelection() throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let original = directory.appendingPathComponent("original.json")
        try writeValidBinding(original)
        let suite = "SetupTests." + UUID().uuidString
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let prefs = PairingPreferences(defaults: defaults)
        let previous = SetupSelection(binding: original, channel: 1, keyboardLabel: "Keychron", mouseLabel: "Logitech")
        prefs.rememberSetup(previous)
        let oldConfig = directory.appendingPathComponent("old-agent.json")
        defaults.set(oldConfig.path, forKey: "agentConfig")
        let before = defaults.data(forKey: "localDeviceSetup")
        var cancelled = PairingTransaction(operation: .join)
        cancelled.cancel()
        XCTAssertThrowsError(try cancelled.finish(exitCode: 0, streamValid: true))
        var failed = PairingTransaction(operation: .join)
        failed.receive(.failed)
        XCTAssertThrowsError(try failed.finish(exitCode: 1, streamValid: true))
        XCTAssertEqual(defaults.data(forKey: "localDeviceSetup"), before)
        XCTAssertEqual(prefs.localSetup, previous)
        XCTAssertEqual(prefs.config, oldConfig)
        XCTAssertFalse(prefs.usesPair)
    }

}
