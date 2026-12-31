import AVFoundation
import AppKit
import Combine

// Configuration and startRunning/stopRunning are blocking operations. Keep
// them on one queue, separate from both the main thread and media playback.
private final class CameraDriver: NSObject, AVCaptureFileOutputRecordingDelegate, @unchecked Sendable {
    let session = AVCaptureSession()
    private let output = AVCaptureMovieFileOutput()
    // A new sheet can open before the previous device has finished stopping.
    private static let queue = DispatchQueue(label:"com.dao.camera",qos:.userInitiated)
    weak var owner: CameraRecorder?

    func prepare() {
        Self.queue.async {
            do {
                guard let video = AVCaptureDevice.default(for:.video) else {
                    throw self.failure("未找到摄像头，请连接设备后重新打开录像。")
                }
                guard let mic = AVCaptureDevice.default(for:.audio) else {
                    throw self.failure("未找到麦克风，请连接设备后重新打开录像。")
                }
                try self.configure(video:video,mic:mic)
                let center = NotificationCenter.default
                center.addObserver(self,selector:#selector(self.interrupted(_:)),
                    name:AVCaptureSession.runtimeErrorNotification,object:self.session)
                for device in [video,mic] {
                    center.addObserver(self,selector:#selector(self.interrupted(_:)),
                        name:AVCaptureDevice.wasDisconnectedNotification,object:device)
                }
                self.session.startRunning()
                guard self.session.isRunning else { throw self.failure("无法启动摄像头，请检查设备是否被占用。") }
                let camera = video.localizedName, microphone = mic.localizedName
                DispatchQueue.main.async { self.owner?.ready(camera:camera,microphone:microphone) }
            } catch {
                let detail = error.localizedDescription
                DispatchQueue.main.async { self.owner?.interrupted(detail) }
            }
        }
    }

    private func failure(_ text:String) -> NSError {
        NSError(domain:"DaoWave.Camera",code:1,userInfo:[NSLocalizedDescriptionKey:text])
    }

    private func configure(video:AVCaptureDevice,mic:AVCaptureDevice) throws {
        session.beginConfiguration()
        defer { session.commitConfiguration() }
        for device in [video,mic] {
            let input = try AVCaptureDeviceInput(device:device)
            guard session.canAddInput(input) else { throw failure("无法连接 " + device.localizedName) }
            session.addInput(input)
        }
        if session.canSetSessionPreset(.hd1920x1080) { session.sessionPreset = .hd1920x1080 }
        else if session.canSetSessionPreset(.high) { session.sessionPreset = .high }
        guard session.canAddOutput(output) else { throw failure("此设备不支持录制影片。") }
        session.addOutput(output)
        guard output.connection(with:.video) != nil, output.connection(with:.audio) != nil else {
            throw failure("请同时连接摄像头和麦克风。")
        }
        output.minFreeDiskSpaceLimit = 128 * 1024 * 1024
    }

    @objc private func interrupted(_ notification:Notification) {
        DispatchQueue.main.async { self.owner?.interrupted("摄像头或麦克风已断开，录制中断。") }
    }

    func start(_ file:URL) {
        Self.queue.async {
            guard self.session.isRunning, !FileManager.default.fileExists(atPath:file.path),
                  self.output.connection(with:.video)?.isActive == true,
                  self.output.connection(with:.audio)?.isActive == true else {
                DispatchQueue.main.async { self.owner?.finished(success:false,detail:"无法开始录像，请检查设备和磁盘。") }
                return
            }
            self.output.startRecording(to:file,recordingDelegate:self)
        }
    }

    func stop() {
        Self.queue.async { if self.output.isRecording { self.output.stopRecording() } }
    }

    func releaseDevices(done:@escaping @MainActor () -> Void) {
        Self.queue.async {
            NotificationCenter.default.removeObserver(self)
            if self.session.isRunning { self.session.stopRunning() }
            // Leave the stopped graph intact until the preview is detached.
            // Removing individual inputs also reconfigures the preview connection.
            DispatchQueue.main.async { done() }
        }
    }

    func fileOutput(_ output:AVCaptureFileOutput,didStartRecordingTo fileURL:URL,
                    from connections:[AVCaptureConnection]) {
        DispatchQueue.main.async { self.owner?.started() }
    }

    func fileOutput(_ output:AVCaptureFileOutput,didFinishRecordingTo outputFileURL:URL,
                    from connections:[AVCaptureConnection],error:Error?) {
        let failure = error as NSError?
        let success = failure == nil || (failure?.userInfo[AVErrorRecordingSuccessfullyFinishedKey] as? Bool) == true
        let detail = failure?.localizedDescription ?? ""
        DispatchQueue.main.async { self.owner?.finished(success:success,detail:detail) }
    }
}

@MainActor
final class CameraRecorder: ObservableObject, Identifiable {
    let id = UUID()
    private let driver = CameraDriver()
    // Keep ownership outside the SwiftUI view. A disappearing sheet must not
    // destroy the preview connection while stopRunning holds the session lock.
    private(set) var previewLayer: AVCaptureVideoPreviewLayer?
    private var releasing = false
    @Published private(set) var take = Recording()
    @Published private(set) var problem = ""
    private(set) var camera = ""
    private(set) var microphone = ""
    private(set) var pending = [URL]()
    private var directory: URL?
    private var leaving = false
    private var onQuit: (() -> Void)?
    private let onSaving: (CameraRecorder) -> Void
    private let onClose: (Object?,String) -> Void

    init(onSaving:@escaping (CameraRecorder) -> Void, onClose:@escaping (Object?,String) -> Void) {
        self.onSaving = onSaving
        self.onClose = onClose
        driver.owner = self
    }

    func open() {
        Bridge.send(["op":"recordings"]) { [weak self] reply in
            guard let self = self, self.take.phase == .preparing else { return }
            guard let data = reply["value"] as? Object, !data.string("directory").isEmpty else {
                self.fail(reply.string("error"))
                return
            }
            let dir = URL(fileURLWithPath:data.string("directory"),isDirectory:true)
            self.directory = dir
            self.pending = (data["files"] as? [String] ?? []).map { dir.appendingPathComponent($0) }
            if self.pending.isEmpty { self.preview() }
            else { self.take.phase = .recovery }
        }
    }

    func preview() {
        guard take.phase == .recovery || take.phase == .preparing else { return }
        take.phase = .preparing
        Task {
            let inputs: [(AVMediaType,String)] = [(.video,"摄像头"),(.audio,"麦克风")]
            for (type,label) in inputs {
                guard take.phase == .preparing else { return }
                let status = AVCaptureDevice.authorizationStatus(for:type)
                var allowed = status == .authorized
                if status == .notDetermined { allowed = await AVCaptureDevice.requestAccess(for:type) }
                guard take.phase == .preparing else { return }
                guard allowed else {
                    fail("请在 macOS「系统设置 → 隐私与安全性 → " + label + "」允许 DaoWave 访问，然后重新打开录像。")
                    return
                }
            }
            driver.prepare()
        }
    }

    fileprivate func ready(camera:String,microphone:String) {
        guard take.phase == .preparing else { return }
        let layer = AVCaptureVideoPreviewLayer(session:driver.session)
        layer.videoGravity = .resizeAspect
        previewLayer = layer
        self.camera = camera
        self.microphone = microphone
        take.phase = .preview
    }

    func start() {
        guard let directory = directory, let file = take.begin(in:directory) else { return }
        driver.start(file)
    }
    fileprivate func started() {
        if take.didStart() { driver.stop() }
    }
    func stop() {
        if take.requestStop() { driver.stop() }
    }

    fileprivate func interrupted(_ detail:String) {
        if take.capturing {
            problem = detail
            stop()
        } else if take.phase == .preparing || take.phase == .preview {
            fail(detail)
        }
    }

    fileprivate func finished(success:Bool,detail:String) {
        guard take.didFinish(success:success), let file = take.file else { return }
        guard success else { fail(detail); return }
        if !detail.isEmpty { problem = detail }
        save(file)
    }

    func recover(_ file:URL) {
        guard take.recover(file) else { return }
        problem = ""
        save(file)
    }

    private func releaseDevices() {
        guard !releasing else { return }
        releasing = true
        previewLayer?.removeFromSuperlayer()
        // Hold the recorder and layer until the capture queue has drained,
        // even if the sheet was dismissed during permission or startup.
        driver.releaseDevices { [self] in
            previewLayer?.session = nil
            previewLayer = nil
        }
    }

    private func save(_ file:URL) {
        // didFinishRecordingTo has finalized the movie. The player retains
        // this recorder during import, independently of the modal sheet.
        leaving = true
        releaseDevices()
        onSaving(self)
        Bridge.send(["op":"saveRecording","name":file.lastPathComponent]) { [weak self] reply in
            guard let self = self, self.take.phase == .saving else { return }
            guard let row = reply["value"] as? Object, !row.string("id").isEmpty else {
                self.fail("录像未入库，已保留在本机。重新打开「录像」可重试。" + reply.string("error"))
                return
            }
            let message = [self.problem, row.string("notice")].filter { !$0.isEmpty }.joined(separator:" ")
            self.close(row,message)
        }
    }

    private func fail(_ description:String) {
        releaseDevices()
        problem = description.isEmpty ? "未能完成录像，请检查摄像头、麦克风和磁盘空间。" : description
        take.phase = .failed
        if leaving { close(nil,problem) }
    }

    // Keep the delegate alive through finalization, including on Cmd-Q.
    func finishAndClose(onQuit:(() -> Void)? = nil) {
        if let onQuit = onQuit { self.onQuit = onQuit }
        leaving = true
        if take.capturing { stop(); return }
        if take.phase != .saving { close(nil,problem) }
    }

    private func close(_ row:Object?,_ message:String) {
        guard take.phase != .closed else { return }
        take.phase = .closed
        releaseDevices()
        onClose(row,message)
        onQuit?()
        onQuit = nil
    }
}
