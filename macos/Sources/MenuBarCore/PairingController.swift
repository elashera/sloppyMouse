import Foundation
import Darwin

// Main-thread polling, like AgentController, avoids callbacks from a previous owned child.
public final class PairingController {
    public var onEvent: ((PairingEvent) -> Void)?
    public var onCompletion: ((Result<PairingEvent, Error>) -> Void)?
    public var active: Bool { process != nil }
    public private(set) var stopping = false
    private let executable: URL
    public let store: URL
    private var process: Process?
    private var input: Pipe?
    private var output: Pipe?
    private var errors: Pipe?
    private var stream: PairingEventStream
    private var transaction: PairingTransaction?
    private var deadline: Date?
    private var stopDeadline: Date?
    private var outputBytes = 0
    private var outputEOF = false
    private var readFailed = false
    private var errorBytes = 0

    public init(executable: URL, store: URL) {
        self.executable = executable
        self.store = store.standardizedFileURL
        stream = PairingEventStream(store: store)
    }

    public func arguments() -> [String] { ["pair-ui", "--store", store.path] }

    public func start(_ command: PairingCommand) throws {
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
        stream = PairingEventStream(store: store)
        transaction = PairingTransaction(operation: command.operation)
        stopping = false
        outputBytes = 0
        outputEOF = false
        readFailed = false
        errorBytes = 0
        stopDeadline = nil
        deadline = Date().addingTimeInterval(command.operation == .offer ? 135 : 45)
        do { try stdin.fileHandleForWriting.write(contentsOf: bytes) }
        catch { cancel(); throw PairingError.helperFailed }
        // Keep stdin open: EOF is the cancellation signal for an outstanding offer.
    }

    public func cancel() {
        guard let child = process else { return }
        transaction?.cancel()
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
                guard outputBytes <= 262144, !stopping else { cancel(); return }
                for event in stream.consume(bytes) {
                    transaction?.receive(event)
                    if transaction?.invalid == true { cancel(); break }
                    // Durable events remain private until exit has been checked below.
                    if case .offer = event { onEvent?(event) }
                    if case .progress = event { onEvent?(event) }
                }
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
        let streamValid = stream.finish() && !readFailed
        let result: Result<PairingEvent, Error>
        do {
            guard let transaction else { throw PairingError.helperFailed }
            result = .success(try transaction.finish(exitCode: child.terminationStatus, streamValid: streamValid))
        } catch { result = .failure(error) }
        try? input?.fileHandleForWriting.close()
        try? output?.fileHandleForReading.close()
        try? errors?.fileHandleForReading.close()
        process = nil
        input = nil
        output = nil
        errors = nil
        transaction = nil
        stopping = false
        deadline = nil
        stopDeadline = nil
        let completion = onCompletion
        onCompletion = nil
        onEvent = nil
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
