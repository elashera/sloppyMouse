import Foundation

public struct AgentStatus {
    public var text = "Disabled"
    public private(set) var invalid = false
    public private(set) var terminalFailure: String?
    public private(set) var seekingPeer = false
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
            case "peer_unavailable":
                if let minutes = object["retry_minutes"] as? Int, minutes > 0 {
                    seekingPeer = false
                    text = "Waiting for the other Mac · retry every \(minutes) min"
                } else {
                    seekingPeer = true
                    text = "Waiting for the other Mac · reconnecting automatically"
                }
            case "peer_listener_retry":
                seekingPeer = false
                text = "Incoming connection unavailable · retrying"
            case "peer_listening":
                seekingPeer = false
                text = "Waiting for the other Mac · listening"
            case "session_suspended": text = "Session unavailable · waiting to resume"
            case "reconnecting": seekingPeer = true; text = "Connection interrupted · reconnecting automatically"
            case "recovery_waiting": text = "Transfer outcome uncertain · waiting for mouse arrival"
            case "recovery_resolved":
                if object["reason"] as? String == "verified_mouse_arrival" {
                    showArrival(object)
                } else {
                    text = "Switch not sent · checking device state"
                }
            case "source_only": text = "Source only · ready to release mouse"
            case "protocol_incompatible":
                let message = "Incompatible version · update sloppyMouse on both Macs"
                terminalFailure = message
                text = message
            case "peer_authenticated": seekingPeer = false; text = "Connected · waiting for baseline"
            case "baseline_ready": text = "Following enabled"
            case "follow_requested", "switch_queued", "source_attempt_observed":
                text = "Transfer pending · arrival unconfirmed"
            case "switch_attempt":
                text = object["outcome"] as? String == "canceled_before_write"
                    ? "Switch not sent · coordinating again"
                    : "Transfer pending · arrival unconfirmed"
            case "mouse_arrival_confirmed":
                showArrival(object)
            case "evidence_wait":
                switch object["reason"] as? String {
                case "mouse_arrival": text = "Waiting for mouse arrival · check its physical channel"
                case "local_access": text = "Check Input Monitoring and the login session on this Mac"
                case "local_observer": text = "Waiting for keyboard observation on this Mac"
                case "peer_observer": text = "Waiting for keyboard observation on the other Mac"
                case "keyboard_ambiguous": text = "Conflicting keyboard observations · waiting for one connection"
                case "mouse_unverified": text = "Neither Mac can verify the mouse · wake it and check its channel"
                case "mouse_ambiguous": text = "Both Macs report the mouse · waiting for one verified owner"
                default: break
                }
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

    private mutating func showArrival(_ object: [String: Any]) {
        switch object["locally_verified"] as? Bool {
        case true: text = "Following · arrival verified"
        case false: text = "Following · mouse verified on the other Mac"
        default: text = "Transfer pending · arrival unconfirmed"
        }
    }

    private mutating func reject() {
        invalid = true
        pending.removeAll()
        text = "Invalid agent output · restart manually"
    }
}
