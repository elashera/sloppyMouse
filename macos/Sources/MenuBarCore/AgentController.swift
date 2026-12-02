import Foundation
import Darwin

// Call on one thread. Polling avoids cross-launch asynchronous callback races.
public final class AgentController {
    public private(set) var status = AgentStatus()
    public var active: Bool { process != nil }
    public private(set) var stopping = false
    private let executable: URL
    private var process: Process?
    private var lifetime: Pipe?
    private var output: Pipe?
    private var errors: Pipe?
    private var failure: String?

    public init(executable: URL) { self.executable = executable }

    public func arguments(config: URL, savedPair: Bool = false, retryMinutes: Int = 30) -> [String] {
        ["agent", "--config", config.path] + (savedPair ? ["--saved-pair-session", "--retry-minutes", String(retryMinutes)] : ["--seconds", "43200"]) + ["--execute"]
    }

    public func start(config: URL, savedPair: Bool = false, retryMinutes: Int = 30) throws {
        guard !active else { throw NSError(domain: "SloppyMouse", code: 1) }
        status = AgentStatus()
        failure = nil
        stopping = false
        let child = Process()
        let stdout = Pipe(), stderr = Pipe()
        child.executableURL = executable
        child.arguments = arguments(config: config, savedPair: savedPair, retryMinutes: retryMinutes)
        let owner = savedPair ? Pipe() : nil
        child.standardInput = owner.map { $0 as Any } ?? FileHandle.nullDevice
        child.standardOutput = stdout
        child.standardError = stderr
        for pipe in [stdout, stderr] {
            let fd = pipe.fileHandleForReading.fileDescriptor
            guard fcntl(fd, F_SETFL, O_NONBLOCK) != -1 else {
                throw NSError(domain: NSPOSIXErrorDomain, code: Int(errno))
            }
        }
        try child.run()
        // Parent must not keep the write ends alive after the child exits.
        try? stdout.fileHandleForWriting.close()
        try? stderr.fileHandleForWriting.close()
        try? owner?.fileHandleForReading.close()
        lifetime = owner
        process = child
        output = stdout
        errors = stderr
        status.text = "Starting · waiting for peer"
    }

    public func stop() {
        guard let child = process else { return }
        try? lifetime?.fileHandleForWriting.close()
        lifetime = nil
        stopping = true
        status.text = "Stopping · wait for agent exit"
        if child.isRunning { child.terminate() }
    }

    public func poll() {
        guard let child = process else { return }
        if let output {
            drain(output) { data in
                if !stopping { status.consume(data) }
            }
        }
        if let errors {
            drain(errors) { _ in
                // Do not retain or display private paths/identifiers from stderr.
                failure = status.terminalFailure ?? "Agent failed · check configuration and Input Monitoring"
            }
        }
        failure = status.terminalFailure ?? failure
        if status.invalid && !stopping {
            failure = status.text
            stop()
        }
        guard !child.isRunning else { return }
        let stopped = stopping
        let exitCode = child.terminationStatus
        lifetime = nil
        process = nil
        output = nil
        errors = nil
        stopping = false
        status.text = stopped ? (failure ?? "Disabled") :
            (failure ?? (exitCode == 0 ? "Session ended · enable to restart" : "Agent stopped · check setup and peer"))
    }

    private func drain(_ pipe: Pipe, consume: (Data) -> Void) {
        var bytes = [UInt8](repeating: 0, count: 4096)
        // Bounded work keeps Disable and Quit responsive even on noisy output.
        for _ in 0..<32 {
            let count = Darwin.read(pipe.fileHandleForReading.fileDescriptor, &bytes, bytes.count)
            if count <= 0 { break }
            consume(Data(bytes.prefix(count)))
        }
    }
}
