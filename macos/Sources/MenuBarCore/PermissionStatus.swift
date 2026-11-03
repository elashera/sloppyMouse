import Foundation

/// Describes the calling app only, never the bundled helper or device readiness.
public enum InputMonitoringStatus: CaseIterable {
    case granted, denied, notDetermined, unavailable

    public var title: String {
        let state: String
        switch self {
        case .granted: state = "Granted"
        case .denied: state = "Not granted"
        case .notDetermined: state = "Not requested"
        case .unavailable: state = "Unknown"
        }
        return "Input Monitoring (app): \(state)"
    }
}

public enum PermissionSettings {
    case inputMonitoring, localNetwork

    public var url: URL {
        let anchor = self == .inputMonitoring ? "Privacy_ListenEvent" : "Privacy_LocalNetwork"
        return URL(string: "x-apple.systempreferences:com.apple.preference.security?\(anchor)")!
    }

    public var pageName: String {
        self == .inputMonitoring ? "Input Monitoring" : "Local Network"
    }
}
