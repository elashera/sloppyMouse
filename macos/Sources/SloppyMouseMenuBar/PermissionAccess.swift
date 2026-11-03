import AppKit
import IOKit.hidsystem
import MenuBarCore

enum PermissionAccess {
    static func inputMonitoring() -> InputMonitoringStatus {
        switch IOHIDCheckAccess(kIOHIDRequestTypeListenEvent) {
        case kIOHIDAccessTypeGranted: return .granted
        case kIOHIDAccessTypeDenied: return .denied
        case kIOHIDAccessTypeUnknown: return .notDetermined
        default: return .unavailable
        }
    }

    // Only called by explicit user actions, never by polling or app launch.
    static func open(_ destination: PermissionSettings) {
        if destination == .inputMonitoring && inputMonitoring() == .notDetermined {
            // Register this app with the normal system consent UI if not listed yet.
            _ = IOHIDRequestAccess(kIOHIDRequestTypeListenEvent)
        }
        guard !NSWorkspace.shared.open(destination.url) else { return }
        NSApp.activate(ignoringOtherApps: true)
        let alert = NSAlert()
        alert.messageText = "Open \(destination.pageName) manually"
        alert.informativeText = "Open System Settings → Privacy & Security → \(destination.pageName), then allow sloppyMouse. If macOS asks you to quit and reopen the app, do so before enabling following again."
        alert.runModal()
    }
}
