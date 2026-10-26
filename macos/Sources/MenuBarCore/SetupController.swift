import Foundation
import Darwin

// Main-thread polling, like AgentController, avoids callbacks from a previous owned child.
public final class SetupController {
    public var onCompletion: ((Result<SetupEvent, Error>) -> Void)?
    public var active: Bool { process != nil }
    public private(set) var stopping = false
    private let executable: URL
    public let store: URL
    private var process: Process?
    private var input: Pipe?
    private var output: Pipe?
    private var errors: Pipe?
    private var stream: SetupEventStream
    private var command: SetupCommand?
    private var deadline: Date?
    private var stopDeadline: Date?
    private var outputBytes = 0
    private var outputEOF = false
    private var readFailed = false
    private var errorBytes = 0

    public init(executable: URL, store: URL) {
        self.executable = executable
        self.store = store.standardizedFileURL
        stream = SetupEventStream(store: store)
    }

    public func arguments() -> [String] { ["setup-ui", "--store", store.path] }

    public func start(_ command: SetupCommand) throws {
        guard !active else { throw PairingError.busy }
        let bytes = try command.encoded()
        let child = Process(), stdin = Pipe(), stdout = Pipe(), stderr = Pipe()
        child.executableURL = executable
        child.arguments = arguments()
        child.standardInput = stdin
        child.standardOutput = stdout
        child.standardError = stderr
        for pipe in [stdout, stderr] {
            guard fcntl(pipe.fileHandleForReading.fileDescriptor, F_SETFL, O_NONBLOCK) != -1 else {
                throw PairingError.helperFailed
            }
        }
        try child.run()
        try? stdin.fileHandleForReading.close()
        try? stdout.fileHandleForWriting.close()
        try? stderr.fileHandleForWriting.close()
        process = child
        input = stdin
        output = stdout
        errors = stderr
        stream = SetupEventStream(store: store)
        self.command = command
        stopping = false
        outputBytes = 0
        outputEOF = false
        readFailed = false
        errorBytes = 0
        stopDeadline = nil
        deadline = Date().addingTimeInterval(30)
        do { try stdin.fileHandleForWriting.write(contentsOf: bytes) }
        catch { cancel(); throw PairingError.helperFailed }
        // The request is newline-delimited. Keep stdin open; EOF cancels owned work.
    }

    public func cancel() {
        guard let child = process else { return }

        stopping = true
        try? input?.fileHandleForWriting.close()
        input = nil
        if child.isRunning { child.terminate() }
        if stopDeadline == nil { stopDeadline = Date().addingTimeInterval(2) }
    }

    public func poll() {
        guard let child = process else { return }
        if let deadline, Date() >= deadline { cancel() }
        if let stopDeadline, Date() >= stopDeadline, child.isRunning {
            // Only the retained, unreaped owned child can be killed here.
            Darwin.kill(child.processIdentifier, SIGKILL)
        }
        if let output {
            outputEOF = drain(output) { bytes in
                outputBytes += bytes.count
                guard outputBytes <= 65536, !stopping else { cancel(); return }
                stream.consume(bytes)
                if stream.invalid { cancel() }
            }
        }
        // Never store or echo stderr, even if a future helper emits a private path.
        if let errors {
            _ = drain(errors) { bytes in
                errorBytes += bytes.count
                if errorBytes > 65536 { cancel() }
            }
        }
        if readFailed { cancel() }
        guard !child.isRunning, outputEOF else { return }
        let result: Result<SetupEvent, Error>
        do {
            guard !stopping, !readFailed, let command else { throw PairingError.helperFailed }
            result = .success(try stream.finish(command: command, exitCode: child.terminationStatus))
        } catch { result = .failure(error) }
        try? input?.fileHandleForWriting.close()
        try? output?.fileHandleForReading.close()
        try? errors?.fileHandleForReading.close()
        process = nil
        input = nil
        output = nil
        errors = nil
        command = nil
        stopping = false
        deadline = nil
        stopDeadline = nil
        let completion = onCompletion
        onCompletion = nil
        completion?(result)
    }

    private func drain(_ pipe: Pipe, consume: (Data) -> Void) -> Bool {
        var bytes = [UInt8](repeating: 0, count: 4096)
        for _ in 0..<16 {
            let count = Darwin.read(pipe.fileHandleForReading.fileDescriptor, &bytes, bytes.count)
            if count == 0 { return true }
            if count < 0 {
                if errno == EAGAIN || errno == EWOULDBLOCK || errno == EINTR { return false }
                readFailed = true
                return true
            }
            consume(Data(bytes.prefix(count)))
        }
        return false
    }
}
