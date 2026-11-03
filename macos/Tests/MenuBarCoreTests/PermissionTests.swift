import XCTest
@testable import MenuBarCore

// Compile-only until the user authorizes test execution.
final class PermissionTests: XCTestCase {
    func testInputMonitoringStatesRemainDistinctAndAppScoped() {
        XCTAssertEqual(InputMonitoringStatus.granted.title, "Input Monitoring (app): Granted")
        XCTAssertEqual(InputMonitoringStatus.denied.title, "Input Monitoring (app): Not granted")
        XCTAssertEqual(InputMonitoringStatus.notDetermined.title, "Input Monitoring (app): Not requested")
        XCTAssertEqual(InputMonitoringStatus.unavailable.title, "Input Monitoring (app): Unknown")
        XCTAssertEqual(Set(InputMonitoringStatus.allCases.map(\.title)).count, 4)
    }

    func testSettingsDestinationsDoNotSharePermissionTypes() {
        XCTAssertEqual(PermissionSettings.inputMonitoring.url.absoluteString,
                       "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent")
        XCTAssertEqual(PermissionSettings.localNetwork.url.absoluteString,
                       "x-apple.systempreferences:com.apple.preference.security?Privacy_LocalNetwork")
    }
}
