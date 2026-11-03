/// Main-thread, single-use authorization for one explicit Connect action.
/// Never persisted: relaunch, Pause and Quit must not resume a session.
public struct ConnectionIntent {
    private var generation: UInt64 = 0
    public private(set) var pending = false
    public init() {}

    public mutating func begin() -> UInt64 {
        generation &+= 1
        pending = true
        return generation
    }

    public mutating func cancel() {
        generation &+= 1
        pending = false
    }

    public func accepts(_ token: UInt64) -> Bool { pending && token == generation }

    public mutating func finish(_ token: UInt64) -> Bool {
        guard accepts(token) else { return false }
        pending = false
        return true
    }
}
