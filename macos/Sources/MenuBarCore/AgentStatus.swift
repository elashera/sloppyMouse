import Foundation

public struct AgentStatus {
    public var text = "Disabled"
    public private(set) var invalid = false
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
            case "recovery_waiting": text = "Recovery · place keyboard and mouse on the same Mac"
            case "peer_authenticated": text = "Connected · waiting for baseline"
            case "baseline_ready": text = "Following enabled"
            case "follow_requested", "source_attempt_observed", "switch_attempt":
                text = "Transfer pending · arrival unconfirmed"
            case "mouse_arrival_confirmed":
                text = object["locally_verified"] as? Bool == true
                    ? "Following · arrival verified" : "Transfer pending · arrival unconfirmed"
            case "evidence_reset", "link_or_observer_failed":
                text = "Recovery required · restore peripherals"
            default: break // Forward-compatible metadata never establishes readiness.
            }
        }
        if pending.count > 65_536 { reject() }
    }

    private mutating func reject() {
        invalid = true
        pending.removeAll()
        text = "Invalid agent output · restart manually"
    }
}
