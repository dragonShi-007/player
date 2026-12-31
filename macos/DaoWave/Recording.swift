import Foundation

// Only the file-output delegate can complete a take. Stop, sleep and quit can
// all arrive before the camera reports that it has started writing.
struct Recording {
    enum Phase {
        case preparing, recovery, preview, starting, recording, stopping, saving, failed, closed
    }
    var phase: Phase = .preparing
    private(set) var file: URL?
    private(set) var started: Date?

    var capturing: Bool { phase == .starting || phase == .recording || phase == .stopping }

    mutating func begin(in directory:URL, now:Date = Date()) -> URL? {
        guard phase == .preview, directory.isFileURL else { return nil }
        let format = DateFormatter()
        format.locale = Locale(identifier:"en_US_POSIX")
        format.dateFormat = "yyyy-MM-dd HH.mm.ss"
        let name = "录像 \(format.string(from:now)) \(UUID().uuidString.prefix(8)).mov"
        file = directory.appendingPathComponent(name)
        phase = .starting
        return file
    }

    // A true return means the caller must issue exactly one stopRecording().
    mutating func didStart(at now:Date = Date()) -> Bool {
        guard started == nil, capturing else { return false }
        started = now
        if phase == .stopping { return true }
        phase = .recording
        return false
    }

    mutating func requestStop() -> Bool {
        guard phase == .recording || phase == .starting else { return false }
        let canStop = phase == .recording
        phase = .stopping
        return canStop
    }

    mutating func didFinish(success:Bool) -> Bool {
        guard capturing else { return false }
        phase = success ? .saving : .failed
        return true
    }

    mutating func recover(_ url:URL) -> Bool {
        guard (phase == .recovery || phase == .failed), url.isFileURL else { return false }
        file = url
        phase = .saving
        return true
    }
}
