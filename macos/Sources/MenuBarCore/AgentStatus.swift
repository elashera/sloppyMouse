import Foundation

public struct AgentStatus {
    public var text = "Disabled"
    public private(set) var invalid = false
    public private(set) var terminalFailure: String?
    private var pending = Data()

    public init() {}

    public mutating func consume(_ data: Data) {
        guard !invalid else { return }
        pending.append(data)
        while let end = pending.firstIndex(of: 10) {
            let line = pending.prefix(upTo: end)
            guard line.count <= 65_536,
                  let object = try? JSONSerialization.jsonObject(with: line) as? [String: Any],
                  let event = object["event"] as? String else {
                reject()
                return
            }
            pending.removeSubrange(...end)
            switch event {
            case "agent_start": text = "Starting · waiting for peer"
            case "peer_unavailable": text = "Waiting for the other Mac · reconnecting automatically"
            case "session_suspended": text = "Session unavailable · waiting to resume"
            case "reconnecting": text = "Connection interrupted · reconnecting automatically"
            case "recovery_waiting": text = "Transfer outcome uncertain · waiting for mouse arrival"
            case "recovery_resolved": text = "Recovery resolved · checking fresh device state"
            case "source_only": text = "Source only · ready to release mouse"
            case "protocol_incompatible":
                let message = "Incompatible version · update sloppyMouse on both Macs"
                terminalFailure = message
                text = message
            case "peer_authenticated": text = "Connected · waiting for baseline"
            case "baseline_ready": text = "Following enabled"
            case "follow_requested", "switch_queued", "source_attempt_observed":
                text = "Transfer pending · arrival unconfirmed"
            case "switch_attempt":
                text = object["outcome"] as? String == "canceled_before_write"
                    ? "Switch not sent · coordinating again"
                    : "Transfer pending · arrival unconfirmed"
            case "mouse_arrival_confirmed":
                text = object["locally_verified"] as? Bool == true
                    ? "Following · arrival verified" : "Transfer pending · arrival unconfirmed"
            case "evidence_reset":
                text = "Refreshing device state · waiting for fresh evidence"
            case "link_or_observer_failed":
                text = "Observation failed · check permissions and devices"
            default: break // Forward-compatible metadata never establishes readiness.
            }
            if let terminalFailure { text = terminalFailure }
        }
        if pending.count > 65_536 { reject() }
    }

    private mutating func reject() {
        invalid = true
        pending.removeAll()
        text = "Invalid agent output · restart manually"
    }
}
