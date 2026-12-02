import XCTest
@testable import MenuBarCore

final class AgentTests: XCTestCase {
    func testLongRetrySuspendsBonjourUntilNextSearch() {
        var status = AgentStatus()
        func feed(_ event: String) { status.consume(Data((event + "\n").utf8)) }
        feed(#"{"event":"reconnecting"}"#)
        feed(#"{"event":"peer_unavailable","retry_minutes":30}"#)
        XCTAssertFalse(status.seekingPeer)
        XCTAssertTrue(status.text.contains("30 min"))
        feed(#"{"event":"reconnecting"}"#)
        XCTAssertTrue(status.seekingPeer)
        feed(#"{"event":"peer_listening"}"#)
        XCTAssertFalse(status.seekingPeer)
    }

    func testSavedPairRetryPreferenceReachesAgentOnRelaunch() throws {
        let suite = UUID().uuidString
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let preferences = PairingPreferences(defaults: defaults)
        XCTAssertEqual(preferences.retryMinutes, 30)
        preferences.retryMinutes = 15
        let restored = PairingPreferences(defaults: defaults)
        let url = URL(fileURLWithPath: "/sample")
        let args = AgentController(executable: url).arguments(config: url, savedPair: true, retryMinutes: restored.retryMinutes)
        XCTAssertEqual(args, ["agent", "--config", url.path, "--saved-pair-session", "--retry-minutes", "15", "--execute"])
    }

    func testStatusRequiresArrivalNotWrite() {
        var status = AgentStatus()
        XCTAssertEqual(status.text, "Disabled")
        status.consume(Data("{\"event\":\"peer_auth".utf8))
        XCTAssertEqual(status.text, "Disabled")
        status.consume(Data("enticated\"}\n".utf8))
        XCTAssertEqual(status.text, "Connected · waiting for baseline")
        status.consume(Data("{\"event\":\"baseline_ready\"}\n".utf8))
        XCTAssertEqual(status.text, "Following enabled")
        status.consume(Data("{\"event\":\"switch_attempt\",\"outcome\":\"Written\"}\n".utf8))
        XCTAssertEqual(status.text, "Transfer pending · arrival unconfirmed")
        status.consume(Data("{\"event\":\"mouse_arrival_confirmed\",\"locally_verified\":false}\n".utf8))
        XCTAssertNotEqual(status.text, "Following · arrival verified")
        status.consume(Data("{\"event\":\"mouse_arrival_confirmed\",\"locally_verified\":true}\n".utf8))
        XCTAssertEqual(status.text, "Following · arrival verified")
        status.consume(Data("{\"event\":\"evidence_reset\"}\n".utf8))
        XCTAssertEqual(status.text, "Refreshing device state · waiting for fresh evidence")
    }

    func testPeerRediscoveryEndsOnAuthenticationAndAnEvidenceWaitNamesTheBlocker() {
        var status = AgentStatus()
        func feed(_ event: String) { status.consume(Data((event + "\n").utf8)) }
        feed(#"{"event":"peer_unavailable"}"#)
        XCTAssertTrue(status.seekingPeer)
        feed(#"{"event":"peer_authenticated"}"#)
        XCTAssertFalse(status.seekingPeer)
        feed(#"{"event":"evidence_wait","reason":"peer_observer"}"#)
        XCTAssertTrue(status.text.contains("other Mac"))
        XCTAssertFalse(status.seekingPeer)
        feed(#"{"event":"reconnecting"}"#)
        XCTAssertTrue(status.seekingPeer)
    }

    func testRecoveryCompletionKeepsConfirmedArrivalOnBothMenus() {
        for local in [true, false] {
            var status = AgentStatus()
            for event in ["mouse_arrival_confirmed", "recovery_resolved"] {
                let bytes = try! JSONSerialization.data(withJSONObject:
                    ["event": event, "reason": "verified_mouse_arrival", "locally_verified": local])
                status.consume(bytes + Data([10]))
                XCTAssertEqual(status.text, local ? "Following · arrival verified" : "Following · mouse verified on the other Mac")
            }
        }
    }

    func testRecoveryStatesRemainNonAuthorizing() {
        var status = AgentStatus()
        for event in ["session_suspended", "reconnecting", "recovery_waiting", "peer_unavailable"] {
            status.consume(Data("{\"event\":\"\(event)\"}\n".utf8))
            XCTAssertFalse(status.invalid)
            XCTAssertNotEqual(status.text, "Following enabled")
        }
    }

    func testRecoveryMessagesDistinguishUncertaintyFromFreshObservation() {
        var status = AgentStatus()
        status.consume(Data("{\"event\":\"recovery_waiting\"}\n".utf8))
        XCTAssertEqual(status.text, "Transfer outcome uncertain · waiting for mouse arrival")
        status.consume(Data("{\"event\":\"switch_attempt\",\"outcome\":\"canceled_before_write\"}\n".utf8))
        XCTAssertEqual(status.text, "Switch not sent · coordinating again")
        status.consume(Data("{\"event\":\"source_only\"}\n".utf8))
        XCTAssertEqual(status.text, "Source only · ready to release mouse")
        status.consume(Data("{\"event\":\"recovery_resolved\"}\n".utf8))
        XCTAssertNotEqual(status.text, "Following · arrival verified")
        status.consume(Data("{\"event\":\"protocol_incompatible\"}\n".utf8))
        XCTAssertEqual(status.terminalFailure, "Incompatible version · update sloppyMouse on both Macs")
        status.consume(Data("{\"event\":\"reconnecting\"}\n".utf8))
        XCTAssertEqual(status.text, status.terminalFailure)
    }

    func testMalformedAndOversizedOutputFailsClosed() {
        var status = AgentStatus()
        status.consume(Data("not-json\n".utf8))
        XCTAssertTrue(status.invalid)
        status = AgentStatus()
        status.consume(Data(repeating: 65, count: 65_537))
        XCTAssertTrue(status.invalid)
    }

    func testOwnedProcessLifecycleAndArguments() throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let executable = directory.appendingPathComponent("fake agent")
        try Data("#!/bin/sh\nprintf '%s\\n' '{\"event\":\"peer_authenticated\"}'\nexec /bin/sleep 30\n".utf8).write(to: executable)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: executable.path)
        let config = directory.appendingPathComponent("agent config.json")
        let controller = AgentController(executable: executable)
        XCTAssertFalse(controller.active)
        XCTAssertEqual(controller.arguments(config: config), ["agent", "--config", config.path, "--seconds", "43200", "--execute"])
        try controller.start(config: config)
        defer { controller.stop() }
        XCTAssertTrue(controller.active)
        XCTAssertThrowsError(try controller.start(config: config))
        controller.stop()
        XCTAssertTrue(controller.active, "Stopping is not stopped until exit is observed")
        let deadline = Date().addingTimeInterval(3)
        while controller.active && Date() < deadline {
            controller.poll()
            Thread.sleep(forTimeInterval: 0.01)
        }
        XCTAssertFalse(controller.active)
        XCTAssertEqual(controller.status.text, "Disabled")
        controller.poll()
        XCTAssertFalse(controller.active, "No automatic restart")
    }
}
