import Foundation
#if canImport(AppKit)
import AppKit

private func releaseView(_ id: UInt) {
    DispatchQueue.main.async {
        guard let address = UnsafeRawPointer(bitPattern: id) else { return }
        Unmanaged<NSView>.fromOpaque(address).takeRetainedValue().removeFromSuperview()
    }
}

#else
private func releaseView(_ id: UInt) { precondition(id == 0) }
#endif

enum Bridge {
    // All blocking libmpv calls run off the main thread, including teardown.
    static let worker = DispatchQueue(label: "com.dao.player", qos: .userInitiated)
    // A recording may require a long cross-volume copy and a decoder probe.
    private static let recordingWorker = DispatchQueue(label:"com.dao.recording.import",qos:.utility)
    static func call(_ request: Object, view: UInt = 0) -> Object {
        guard var bytes = try? JSONSerialization.data(withJSONObject: request) else {
            releaseView(view)
            return ["error": "无法读取请求"]
        }
        bytes.append(0)
        defer { bytes.resetBytes(in: 0..<bytes.count) }
        return bytes.withUnsafeBytes { (raw: UnsafeRawBufferPointer) -> Object in
            guard let ptr = dao_call(raw.bindMemory(to: CChar.self).baseAddress, view, releaseView) else {
                return ["error": "播放核心未响应"]
            }
            defer { dao_free(ptr) }
            let data = Data(bytesNoCopy: ptr, count: strlen(ptr), deallocator: .none)
            guard let reply = (try? JSONSerialization.jsonObject(with: data)) as? Object else {
                return ["error": "无法读取播放状态"]
            }
            return reply
        }
    }
    static func fetchLibrary(_ operation:String, force:Bool = false,
                             done:@escaping (LibrarySnapshot?,String?) -> Void) {
        worker.async {
            let result = call(["op":operation,"force":force])
            let snapshot = (result["value"] as? Object).map(LibrarySnapshot.init)
            let error = result["error"] as? String
            DispatchQueue.main.async { done(snapshot,error) }
        }
    }

    static func send(_ request: Object, view: UInt = 0, done: @escaping (Object) -> Void) {
        let queue = request.string("op") == "saveRecording" ? recordingWorker : worker
        queue.async {
            let reply = call(request, view: view)
            DispatchQueue.main.async { done(reply) }
        }
    }
}

// Invalidate requests both before entering libmpv and before publishing results.
final class LatestRequest: @unchecked Sendable {
    private let lock = NSLock()
    private var version = 0
    func issue() -> Int {
        lock.lock(); defer { lock.unlock() }
        version &+= 1
        return version
    }
    func current(_ ticket:Int) -> Bool {
        lock.lock(); defer { lock.unlock() }
        return ticket == version
    }
    func invalidate() { _ = issue() }
}
