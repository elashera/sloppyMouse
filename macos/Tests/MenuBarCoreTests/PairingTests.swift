import XCTest
@testable import MenuBarCore

final class PairingTests: XCTestCase {
    private let store = URL(fileURLWithPath: "/private/pair-test/pairs", isDirectory: true)
    private let pairID = String(repeating: "a", count: 32)
    private let localID = String(repeating: "b", count: 32)
    private let peerID = String(repeating: "c", count: 32)

    private func profileObject(state: String = "paired") -> [String: Any] {
        ["state": state, "profile": store.appendingPathComponent(pairID).path,
         "config": store.appendingPathComponent(pairID).appendingPathComponent("agent.json").path,
         "local_service": localID, "peer_service": peerID,
         "local_port": 24873, "peer_port": 24874, "peer_host": "other-mac"]
    }

    private func frame(_ object: [String: Any]) throws -> Data {
        var data = try JSONSerialization.data(withJSONObject: object)
        data.append(10)
        return data
    }

    private func profile() throws -> PairingProfile {
        var parser = PairingEventStream(store: store)
        guard case .paired(let profile) = try XCTUnwrap(parser.consume(frame(profileObject())).first) else {
            throw PairingError.invalidOutput
        }
        return profile
    }

    func testLoginRestoreBelongsToOnePairAndPauseSurvivesRelaunch() throws {
        let name = "login-test-" + UUID().uuidString
        let defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        let preferences = PairingPreferences(defaults: defaults)
        preferences.remember(try profile())
        XCTAssertFalse(preferences.resumeAtLogin)
        preferences.setLoginPair(true)
        XCTAssertTrue(PairingPreferences(defaults: defaults).resumeAtLogin)
        preferences.setLoginPaused(true)
        XCTAssertFalse(PairingPreferences(defaults: defaults).resumeAtLogin)
        preferences.setLoginPaused(false)
        XCTAssertTrue(preferences.resumeAtLogin)
        preferences.selectManual(URL(fileURLWithPath: "/separate/manual.json"))
        preferences.selectSaved(try profile())
        XCTAssertFalse(preferences.resumeAtLogin)
        preferences.setLoginPair(true)
        preferences.forget()
        XCTAssertFalse(preferences.resumeAtLogin)
    }

    func testCommandsUsePrivateVersionedPayloadNotArguments() throws {
        let binding = URL(fileURLWithPath: "/private/local/binding.json")
        let command = try PairingCommand.join(binding: binding, channel: 2, endpoint: "192.168.1.5:24873",
                                              session: pairID, code: "00123456")
        let payload = try XCTUnwrap(JSONSerialization.jsonObject(with: command.encoded()) as? [String: Any])
        XCTAssertEqual(payload["version"] as? Int, 1)
        XCTAssertEqual(payload["action"] as? String, "join")
        XCTAssertEqual(payload["code"] as? String, "00123456")
        XCTAssertEqual(payload["channel"] as? Int, 2)
        let controller = PairingController(executable: URL(fileURLWithPath: "/not-executed/helper"), store: store)
        XCTAssertEqual(controller.arguments(), ["pair-ui", "--store", store.path])
        XCTAssertFalse(controller.arguments().contains("00123456"))
        XCTAssertFalse(controller.active)
        controller.cancel()
        controller.poll()
        XCTAssertFalse(controller.active)
    }

    func testRejectsInvalidCodesChannelsSessionsAndEndpoints() {
        let binding = URL(fileURLWithPath: "/private/local/binding.json")
        for code in ["1234567", "123456789", "1234567x", "１２３４５６７８", "1234\n678"] {
            XCTAssertThrowsError(try PairingCommand.join(binding: binding, channel: 1,
                endpoint: "192.168.1.5:24873", session: pairID, code: code))
        }
        XCTAssertThrowsError(try PairingCommand.offer(binding: binding, channel: 0))
        XCTAssertThrowsError(try PairingCommand.offer(binding: binding, channel: 4))
        XCTAssertThrowsError(try PairingCommand.offer(binding: binding, channel: 1, port: 0))
        XCTAssertThrowsError(try PairingCommand.join(binding: binding, channel: 1,
            endpoint: "192.168.1.5:24873", session: "not-a-session", code: "12345678"))
        for endpoint in ["mac.local:1234", "[::1]:1234", "0.0.0.0:1234", "224.0.0.1:1234",
                         "192.168.1.1:0", "192.168.1.1:65536", "192.168.01.1:24873"] {
            XCTAssertFalse(PairingValidation.endpoint(endpoint), endpoint)
        }
        XCTAssertTrue(PairingValidation.endpoint("192.168.1.5:24873"))
    }

    func testResolvedAddressesSkipIPv6AndMismatchedIPv4() {
        func ipv4(_ address: String, port: UInt16) -> Data {
            var value = sockaddr_in()
            value.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
            value.sin_family = sa_family_t(AF_INET)
            value.sin_port = port.bigEndian
            inet_pton(AF_INET, address, &value.sin_addr)
            return withUnsafeBytes(of: &value) { Data($0) }
        }
        var v6 = sockaddr_in6()
        v6.sin6_len = UInt8(MemoryLayout<sockaddr_in6>.size)
        v6.sin6_family = sa_family_t(AF_INET6)
        v6.sin6_port = UInt16(24873).bigEndian
        inet_pton(AF_INET6, "fe80::1", &v6.sin6_addr)
        let ipv6 = withUnsafeBytes(of: &v6) { Data($0) }
        // NetService reports each address separately, so IPv6 alone is "not yet", not an endpoint.
        XCTAssertNil(PairingValidation.ipv4Endpoint(addresses: [ipv6], port: 24873))
        XCTAssertEqual(PairingValidation.ipv4Endpoint(addresses: [ipv6, ipv4("192.168.1.5", port: 24873)],
                                                      port: 24873), "192.168.1.5:24873")
        XCTAssertNil(PairingValidation.ipv4Endpoint(addresses: [ipv4("192.168.1.5", port: 24874)], port: 24873))
        XCTAssertNil(PairingValidation.ipv4Endpoint(addresses: [ipv4("192.168.1.5", port: 24873).prefix(8)],
                                                    port: 24873))
        XCTAssertNil(PairingValidation.ipv4Endpoint(addresses: [ipv4("224.0.0.1", port: 24873)], port: 24873))
    }

    func testBoundedStreamingAndStrictShapes() throws {
        var parser = PairingEventStream(store: store)
        let data = try frame(profileObject())
        XCTAssertTrue(parser.consume(data.prefix(20)).isEmpty)
        XCTAssertEqual(parser.consume(data.dropFirst(20)), [.paired(try profile())])
        XCTAssertTrue(parser.finish())
        parser = PairingEventStream(store: store)
        _ = parser.consume(Data(repeating: 65, count: 16385))
        XCTAssertTrue(parser.invalid)
        parser = PairingEventStream(store: store)
        _ = parser.consume(Data("{\"state\":\"forgotten\"}".utf8))
        XCTAssertFalse(parser.finish(), "Unterminated output cannot commit")
        let malformed: [[String: Any]] = [
            ["state": "forgotten", "extra": true], ["state": "unknown"],
            ["state": "offer", "session": pairID, "code": "12345678", "port": true, "expires_in": 120],
            ["state": "progress", "message": String(repeating: "a", count: 257)],
            ["state": "failed", "message": "private\npath"]
        ]
        for object in malformed {
            parser = PairingEventStream(store: store)
            XCTAssertTrue(try parser.consume(frame(object)).isEmpty)
            XCTAssertTrue(parser.invalid)
        }
        parser = PairingEventStream(store: store)
        for _ in 0..<64 { _ = try parser.consume(frame(["state": "progress", "message": "working"])) }
        XCTAssertFalse(parser.invalid)
        _ = try parser.consume(frame(["state": "progress", "message": "working"]))
        XCTAssertTrue(parser.invalid, "A child cannot stream unlimited operation events")
    }

    func testRejectsForeignProfilesAndUnexpectedConfigPaths() throws {
        let substitutions: [[String: Any]] = [
            ["profile": "/tmp/" + pairID],
            ["profile": store.appendingPathComponent("not-a-managed-id").path],
            ["config": store.appendingPathComponent(pairID).appendingPathComponent("pair.key").path],
            ["local_service": peerID], ["peer_port": 0], ["peer_host": String(repeating: "x", count: 129)]
        ]
        for changes in substitutions {
            var object = profileObject()
            object.merge(changes) { _, new in new }
            var parser = PairingEventStream(store: store)
            XCTAssertTrue(try parser.consume(frame(object)).isEmpty)
            XCTAssertTrue(parser.invalid)
        }
    }

    func testTerminalOutputRequiresSuccessfulExitAndExpectedOperation() throws {
        let paired = PairingEvent.paired(try profile())
        var join = PairingTransaction(operation: .join)
        join.receive(.progress)
        XCTAssertThrowsError(try join.finish(exitCode: 0, streamValid: true))
        join.receive(paired)
        XCTAssertEqual(try join.finish(exitCode: 0, streamValid: true), paired)
        XCTAssertThrowsError(try join.finish(exitCode: 1, streamValid: true))
        XCTAssertThrowsError(try join.finish(exitCode: 0, streamValid: false))
        var wrong = PairingTransaction(operation: .load)
        wrong.receive(paired)
        XCTAssertThrowsError(try wrong.finish(exitCode: 0, streamValid: true))
        var duplicate = PairingTransaction(operation: .join)
        duplicate.receive(paired)
        duplicate.receive(paired)
        XCTAssertTrue(duplicate.invalid)
        var cancelled = join
        cancelled.cancel()
        XCTAssertThrowsError(try cancelled.finish(exitCode: 0, streamValid: true))
        var late = PairingTransaction(operation: .join)
        late.cancel()
        late.receive(paired)
        XCTAssertThrowsError(try late.finish(exitCode: 0, streamValid: true))
    }

    func testOfferMustPrecedeItsOwnCommitAndMayOccurOnlyOnce() throws {
        var offer = PairingTransaction(operation: .offer)
        let display = PairingEvent.offer(session: pairID, code: "00123456", port: 4567, expiresIn: 120)
        offer.receive(display)
        XCTAssertThrowsError(try offer.finish(exitCode: 0, streamValid: true))
        offer.receive(.paired(try profile()))
        XCTAssertNoThrow(try offer.finish(exitCode: 0, streamValid: true))
        var wrong = PairingTransaction(operation: .offer)
        wrong.receive(.paired(try profile()))
        XCTAssertTrue(wrong.invalid)
        var duplicate = PairingTransaction(operation: .offer)
        duplicate.receive(display)
        duplicate.receive(display)
        XCTAssertTrue(duplicate.invalid)
    }

    func testDisplayLabelsAreBoundedAndRemoveControls() {
        let label = PairingValidation.label("Mac\n\t" + String(repeating: "😀", count: 100))
        XCTAssertFalse(label.contains("\n"))
        XCTAssertFalse(label.contains("\t"))
        XCTAssertLessThanOrEqual(label.utf8.count, 160)
    }

    func testGenerationRejectsCancelledAndPriorResolvers() {
        var generation = PairingGeneration()
        let first = generation.begin()
        XCTAssertTrue(generation.accepts(first))
        let cancel = generation.begin()
        XCTAssertFalse(generation.accepts(first))
        XCTAssertTrue(generation.accepts(cancel))
        let next = generation.begin()
        XCTAssertFalse(generation.accepts(cancel))
        XCTAssertTrue(generation.accepts(next))
    }

    func testPreferencesSurviveRelaunchAndRestoreManualConfigOnForget() throws {
        let suite = "PairingTests." + UUID().uuidString
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let preferences = PairingPreferences(defaults: defaults)
        let manual = URL(fileURLWithPath: "/private/local/original-agent.json")
        preferences.selectManual(manual)
        XCTAssertFalse(preferences.usesPair)
        let value = try profile()
        preferences.remember(value)
        let reopened = PairingPreferences(defaults: defaults)
        XCTAssertEqual(reopened.profile, value.profile)
        XCTAssertEqual(reopened.config, value.config)
        XCTAssertTrue(reopened.usesPair)
        reopened.forget()
        XCTAssertNil(reopened.profile)
        XCTAssertEqual(reopened.config, manual)
        XCTAssertFalse(reopened.usesPair)
        // A failed helper operation never calls remember/forget: no defaults mutation.
        let before = defaults.dictionaryRepresentation()
        var failed = PairingTransaction(operation: .forget)
        failed.receive(.forgotten)
        XCTAssertThrowsError(try failed.finish(exitCode: 1, streamValid: true))
        XCTAssertEqual(defaults.dictionaryRepresentation() as NSDictionary, before as NSDictionary)
    }

    func testManualSelectionKeepsTrustAndManagedReselectionPreservesExternalFallback() throws {
        let suite = "PairingTests." + UUID().uuidString
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let preferences = PairingPreferences(defaults: defaults)
        let value = try profile()
        let manual = URL(fileURLWithPath: "/private/local/manual.json")
        preferences.selectManual(manual)
        preferences.remember(value)
        // Exact reported sequence: save P, choose P/agent.json manually, then forget P.
        preferences.selectManual(value.config)
        XCTAssertTrue(preferences.usesPair)
        XCTAssertEqual(defaults.string(forKey: "manualAgentConfig"), manual.path)
        let reopened = PairingPreferences(defaults: defaults)
        reopened.forget()
        XCTAssertEqual(reopened.config, manual)
        XCTAssertNil(reopened.profile)
        XCTAssertFalse(reopened.usesPair)
        XCTAssertEqual(defaults.string(forKey: "manualAgentConfig"), manual.path)
    }

    func testManagedSelectionCleanupIgnoresStaleSelectionFlagAfterReopening() throws {
        let value = try profile()
        let manual = URL(fileURLWithPath: "/private/local/manual.json")
        let internalVariant = value.profile.path + "/nested/../agent.json"
        let internalFallback = value.profile.path + "/./agent.json"
        for flag in [false, true] {
            for fallback in [manual.path, internalFallback] {
                let suite = "PairingTests." + UUID().uuidString
                let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
                defer { defaults.removePersistentDomain(forName: suite) }
                defaults.set(value.profile.path + "/./", forKey: "pairedProfile")
                defaults.set(internalVariant, forKey: "agentConfig")
                defaults.set(fallback, forKey: "manualAgentConfig")
                defaults.set(flag, forKey: "pairedProfileSelected")
                let reopened = PairingPreferences(defaults: defaults)
                reopened.forget()
                if fallback == manual.path {
                    XCTAssertEqual(reopened.config, manual)
                    XCTAssertEqual(defaults.string(forKey: "manualAgentConfig"), manual.path)
                } else {
                    XCTAssertNil(reopened.config)
                    XCTAssertNil(defaults.string(forKey: "manualAgentConfig"))
                }
                XCTAssertNil(reopened.profile)
                XCTAssertFalse(reopened.usesPair)
            }
        }
    }

    func testExternalSelectionSurvivesForgetAndInternalFallbackIsPurged() throws {
        let suite = "PairingTests." + UUID().uuidString
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let value = try profile()
        let manual = URL(fileURLWithPath: "/private/local/manual.json")
        defaults.set(value.profile.path, forKey: "pairedProfile")
        defaults.set(manual.path, forKey: "agentConfig")
        defaults.set(value.profile.path + "/sub/../agent.json", forKey: "manualAgentConfig")
        defaults.set(false, forKey: "pairedProfileSelected")
        let reopened = PairingPreferences(defaults: defaults)
        reopened.forget()
        XCTAssertEqual(reopened.config, manual)
        XCTAssertNil(defaults.string(forKey: "manualAgentConfig"))
    }

    func testNormalizedManagedReselectionAndOtherInternalFilesNeverReplaceFallback() throws {
        let suite = "PairingTests." + UUID().uuidString
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let preferences = PairingPreferences(defaults: defaults)
        let value = try profile()
        let manual = URL(fileURLWithPath: "/private/local/manual.json")
        preferences.selectManual(manual)
        preferences.remember(value)
        preferences.selectManual(URL(fileURLWithPath: value.profile.path + "/sub/../agent.json"))
        XCTAssertTrue(preferences.usesPair)
        XCTAssertEqual(preferences.config?.standardizedFileURL, value.config.standardizedFileURL)
        preferences.selectManual(value.profile.appendingPathComponent("binding.json"))
        XCTAssertEqual(preferences.config?.standardizedFileURL, value.config.standardizedFileURL)
        XCTAssertEqual(defaults.string(forKey: "manualAgentConfig"), manual.path)
        // A sibling with the same textual prefix is not inside P.
        let sibling = URL(fileURLWithPath: value.profile.path + "-manual/agent.json")
        preferences.selectManual(sibling)
        XCTAssertFalse(preferences.usesPair)
        preferences.forget()
        XCTAssertEqual(preferences.config, sibling)
    }

    func testRememberDoesNotCaptureManagedConfigAsFallbackWhenBooleanIsStale() throws {
        let suite = "PairingTests." + UUID().uuidString
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let value = try profile()
        let manual = URL(fileURLWithPath: "/private/local/manual.json")
        defaults.set(value.profile.path, forKey: "pairedProfile")
        defaults.set(value.profile.path + "/./agent.json", forKey: "agentConfig")
        defaults.set(manual.path, forKey: "manualAgentConfig")
        defaults.set(false, forKey: "pairedProfileSelected")
        let preferences = PairingPreferences(defaults: defaults)
        preferences.remember(value)
        XCTAssertEqual(defaults.string(forKey: "manualAgentConfig"), manual.path)
        preferences.forget()
        XCTAssertEqual(preferences.config, manual)
    }

    func testPrefillReadsOnlyBoundedLocalFieldsAndResolvesRelativeBinding() throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let config = directory.appendingPathComponent("agent.json")
        try Data("{\"binding\":\"binding.json\",\"local_channel\":2,\"key\":\"never-open-this\"}".utf8).write(to: config)
        let selection = try XCTUnwrap(PairingLocalSelection.fromConfig(config))
        XCTAssertEqual(selection.binding, directory.appendingPathComponent("binding.json"))
        XCTAssertEqual(selection.channel, 2)
        try Data(repeating: 32, count: 65537).write(to: config)
        XCTAssertNil(PairingLocalSelection.fromConfig(config))
        try Data("{\"binding\":\"binding.json\",\"local_channel\":0}".utf8).write(to: config)
        XCTAssertNil(PairingLocalSelection.fromConfig(config))
    }
}
