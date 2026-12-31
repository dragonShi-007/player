import AppKit
import SwiftUI

// Keep posters in the visible rows only. Never write plaintext frames to disk.
private enum Posters {
    static let worker: OperationQueue = {
        let queue = OperationQueue()
        queue.qualityOfService = .utility
        queue.maxConcurrentOperationCount = 1
        return queue
    }()

    static func frame(_ path:String,large:Bool) -> Data? {
        guard let bin = Bundle.main.executableURL?.deletingLastPathComponent() else { return nil }
        let task = Process()
        task.executableURL = bin.appendingPathComponent("ffmpeg")
        task.arguments = ["-nostdin","-v","error","-protocol_whitelist","file,pipe","-threads","1",
                          "-ss","0.5","-i",path,"-map","0:v:0","-frames:v","1",
                          "-vf",large ? "scale=960:540:force_original_aspect_ratio=decrease" : "scale=240:136:force_original_aspect_ratio=decrease",
                          "-threads","1","-c:v","mjpeg","-f","image2pipe","pipe:1"]
        let pipe = Pipe()
        task.standardOutput = pipe
        task.standardError = FileHandle.nullDevice
        do { try task.run() } catch { return nil }
        DispatchQueue.global(qos:.utility).asyncAfter(deadline:.now()+6) {
            if task.isRunning { task.terminate() }
        }
        let data = pipe.fileHandleForReading.readDataToEndOfFile()
        task.waitUntilExit()
        return task.terminationStatus == 0 ? data : nil
    }
}

struct VideoPoster: View {
    let item: Media
    let enabled: Bool
    var large = false
    @State private var image: NSImage?
    @State private var operation: BlockOperation?

    var body: some View {
        ZStack {
            Color.black.opacity(0.45)
            if let image = image, enabled, item.kind == "video" {
                Image(nsImage:image).resizable().scaledToFill()
            } else {
                Image(systemName:enabled ? "film" : "film.stack").foregroundColor(.secondary)
            }
        }.frame(width:large ? nil : 98,height:large ? nil : 58).clipShape(RoundedRectangle(cornerRadius:large ? 0 : 9))
            .onAppear { load() }
            .onChange(of:item.row.string("path")) { _ in load() }
            .onChange(of:PosterCache.key(item,large:large)) { _ in load() }
            .onChange(of:enabled) { _ in load() }
            .onDisappear { operation?.cancel(); operation = nil; image = nil }
    }

    private func load() {
        operation?.cancel()
        image = nil
        let path = item.row.string("path")
        guard enabled, !path.isEmpty, let key = PosterCache.key(item,large:large) else { return }
        let cache = PosterCache.shared
        let generation = cache.generation()
        let highResolution = large
        let job = BlockOperation()
        job.addExecutionBlock { [weak job] in
            guard job?.isCancelled == false,
                  let data = cache.load(key,generation:generation,produce:{
                      Posters.frame(path,large:highResolution)
                  }) else { return }
            DispatchQueue.main.async {
                if job?.isCancelled == false, generation == cache.generation() { image = NSImage(data:data) }
            }
        }
        operation = job
        Posters.worker.addOperation(job)
    }
}
