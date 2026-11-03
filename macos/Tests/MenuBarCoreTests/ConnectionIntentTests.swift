import XCTest
@testable import MenuBarCore

// Authored regression cases; execution is left to the user.
final class ConnectionIntentTests: XCTestCase {
    func testLaunchHasNoIntentAndCompletionIsSingleUse() {
        var intent = ConnectionIntent()
        XCTAssertFalse(intent.pending)
        XCTAssertFalse(intent.finish(0))
        let token = intent.begin()
        XCTAssertTrue(intent.pending)
        XCTAssertTrue(intent.finish(token))
        XCTAssertFalse(intent.pending)
        XCTAssertFalse(intent.finish(token))
    }

    func testPauseRejectsLatePreparationAndNewAttemptRejectsOldCompletion() {
        var intent = ConnectionIntent()
        let old = intent.begin()
        intent.cancel()
        XCTAssertFalse(intent.finish(old))
        let current = intent.begin()
        XCTAssertFalse(intent.accepts(old))
        XCTAssertTrue(intent.accepts(current))
        XCTAssertFalse(intent.finish(old))
        XCTAssertTrue(intent.pending)
        XCTAssertTrue(intent.finish(current))
    }
}
