import XCTest
@testable import MenuBarCore

final class VerifierProbes: XCTestCase {
    func fake(_ script: String) throws -> (URL, URL) {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        let exe = root.appendingPathComponent("fake")
        try Data(("#!/bin/sh\n" + script).utf8).write(to: exe)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: exe.path)
        return (root, exe)
    }
    func untilStopped(_ c: AgentController, seconds: Double = 4) {
        let deadline = Date().addingTimeInterval(seconds)
        while c.active && Date() < deadline { c.poll(); Thread.sleep(forTimeInterval: 0.01) }
        XCTAssertFalse(c.active)
    }
    func testChunkedUnknownAndOversizedLines() {
        var s = AgentStatus()
        let event = Data("{\"event\":\"baseline_ready\"}\n".utf8)
        for byte in event { s.consume(Data([byte])) }
        XCTAssertEqual(s.text, "Following enabled")
        s.consume(Data("{\"event\":\"future_state\",\"message\":\"private detail\"}\n".utf8))
        XCTAssertEqual(s.text, "Following enabled")
        s.consume(Data(repeating: 65, count: 65_537) + Data([10]))
        XCTAssertTrue(s.invalid)
        s.consume(event)
        XCTAssertNotEqual(s.text, "Following enabled")
    }
    func testFailureNoRestartAndPrivateStderrDiscarded() throws {
        let (root, exe) = try fake("printf 'private config path and identifier' >&2\nexit 7\n")
        defer { try? FileManager.default.removeItem(at: root) }
        let c = AgentController(executable: exe)
        try c.start(config: root.appendingPathComponent("missing"))
        untilStopped(c)
        XCTAssertEqual(c.status.text, "Agent failed · check configuration and Input Monitoring")
        for _ in 0..<20 { c.poll() }
        XCTAssertFalse(c.active)
    }
    func testMalformedOutputStopsOwnedChildOnly() throws {
        let (root, exe) = try fake("printf 'bad json\\n'\nexec /bin/sleep 30\n")
        defer { try? FileManager.default.removeItem(at: root) }
        let other = Process(); other.executableURL = URL(fileURLWithPath: "/bin/sleep"); other.arguments = ["30"]
        try other.run(); defer { other.terminate(); other.waitUntilExit() }
        let c = AgentController(executable: exe)
        try c.start(config: root)
        untilStopped(c)
        XCTAssertEqual(c.status.text, "Invalid agent output · restart manually")
        XCTAssertTrue(other.isRunning)
    }
    func testPressureAndStopRemainBounded() throws {
        let (root, exe) = try fake("i=0; while [ $i -lt 10000 ]; do printf '{\"event\":\"future\"}\\n'; printf 'private\\n' >&2; i=$((i+1)); done\nexec /bin/sleep 30\n")
        defer { try? FileManager.default.removeItem(at: root) }
        let c = AgentController(executable: exe)
        try c.start(config: root)
        for _ in 0..<10 {
            let begin = Date(); c.poll()
            XCTAssertLessThan(Date().timeIntervalSince(begin), 0.5)
            Thread.sleep(forTimeInterval: 0.01)
        }
        c.stop(); XCTAssertTrue(c.active)
        untilStopped(c)
    }
    func testFailedLaunchStaysDisabled() {
        let c = AgentController(executable: URL(fileURLWithPath: "/nonexistent/sloppymouse"))
        XCTAssertThrowsError(try c.start(config: URL(fileURLWithPath: "/fake")))
        XCTAssertFalse(c.active)
        XCTAssertEqual(c.status.text, "Disabled")
    }
}
