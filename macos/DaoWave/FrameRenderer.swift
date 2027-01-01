import AppKit
import QuartzCore
import CoreVideo

// Fallback for unavailable Cocoa output and for opt-in AVKit sample buffers.
// Never queue another draw until the previous frame has reached the layer.
@MainActor
final class FrameRenderer {
    private var output: MetalOutput?
    private var failures = 0
    private var fallback: (() -> Void)?
    private var schedule = FrameSchedule()
    private let sourceFPS: Double
    var playbackRate = 1.0
    private let canvas: NSView
    private let size: CGSize
    private var timer: Timer?
    private var waiting = false
    private var previous = CGSize.zero
    weak var picture: SystemPicture? {
        didSet { buffers = picture == nil ? nil : PictureFrames() }
    }
    private var buffers: PictureFrames?
    var paused = false {
        didSet {
            guard paused != oldValue, timer != nil else { return }
            picture?.update(paused:paused)
            startTimer()
        }
    }

    init(canvas:NSView, width:Double, height:Double,metal:Bool,hdr:Bool,fps:Double,fallback:@escaping () -> Void) {
        self.canvas = canvas
        sourceFPS = fps
        size = CGSize(width:width,height:height)
        canvas.wantsLayer = true
        canvas.layer?.contentsGravity = .resizeAspect
        if metal {
            guard let gpu = MetalOutput(canvas:canvas,hdr:hdr) else {
                DispatchQueue.main.async { fallback() }
                return
            }
            output = gpu
            self.fallback = fallback
        }
        startTimer()
    }
    private func startTimer() {
        timer?.invalidate()
        // A paused window only needs to detect resize/backing-scale changes.
        // Seeks, window transfers and PiP transitions explicitly call redraw().
        let next = Timer(timeInterval:paused ? 0.16 : 1.0/60, repeats:true) { [weak self] _ in
            DispatchQueue.main.async { self?.draw() }
        }
        RunLoop.main.add(next,forMode:.common)
        timer = next
    }
    func stop() {
        timer?.invalidate()
        timer = nil
        output?.layer.removeFromSuperlayer()
        output = nil
        fallback = nil
        canvas.layer?.contents = nil
    }
    func redraw() {
        previous = .zero
        draw()
    }
    private func draw() {
        guard timer != nil, !waiting, size.width > 0, size.height > 0 else { return }
        let target = picture
        guard target != nil || canvas.window?.occlusionState.contains(.visible) == true else { return }
        if let pip = target, !pip.ready { return }
        let bounds = canvas.convertToBacking(canvas.bounds)
        let limit = target?.preferredSize ?? .zero
        let ratio = target == nil
            ? min(1,min(3840,bounds.width)/size.width,min(2160,bounds.height)/size.height)
            : min(1,limit.width/size.width,limit.height/size.height)
        let width = Int(size.width * ratio), height = Int(size.height * ratio)
        guard width > 0, height > 0 else { return }
        let current = CGSize(width:width,height:height)
        let force = current != previous
        output?.layout(canvas.bounds,pixels:current,hidden:target != nil)
        let fps = sourceFPS * playbackRate
        let pictureFPS = fps > 0 ? min(30,max(24,ceil(fps))) : 30
        let interval = target == nil ? 0 : 1 / pictureFPS - 0.003
        guard schedule.take(dao_frame_revision(),at:CACurrentMediaTime(),force:force,
                            paused:paused,fps:fps,minimumInterval:interval) else { return }
        previous = current
        waiting = true
        let caption = target?.caption ?? ""
        let pool = buffers
        if let gpu = output {
            Bridge.worker.async { [weak self,weak target] in
                let frames = pool ?? gpu.pool
                let pixel = frames.acquire(width:width,height:height,hdr:gpu.hdr)
                let state = pixel.map { dao_surface(Unmanaged.passUnretained($0).toOpaque(), force ? 1 : 0) } ?? -1
                let updated = state == 1
                let sample = updated ? pixel.flatMap { pool?.sample($0,caption:caption) } : nil
                let failed = state < 0 || (updated && (pool == nil ? !gpu.present(pixel!) : sample == nil))
                DispatchQueue.main.async { [weak self,weak target] in
                    guard let self = self, self.timer != nil else { return }
                    self.waiting = false
                    guard self.picture === target, self.previous == current else { self.previous = .zero; return }
                    self.failures = failed ? self.failures + 1 : 0
                    if self.failures >= 3 { self.fallback?(); return }
                    if failed || (force && !updated) { self.previous = .zero }
                    if let sample = sample { target?.enqueue(sample) }
                }
            }
            return
        }
        Bridge.worker.async { [weak self] in
            let image = Self.frame(width:width,height:height,force:force)
            let sample = image.flatMap { pool?.make($0,caption:caption) }
            DispatchQueue.main.async { [weak self, weak target] in
                guard let self = self, self.timer != nil else { return }
                self.waiting = false
                guard let image = image else {
                    if force { self.previous = .zero }
                    return
                }
                if let target = target, self.picture === target {
                    if let sample = sample { target.enqueue(sample) }
                    return
                }
                guard self.picture == nil, pool == nil else { return }
                CATransaction.begin()
                CATransaction.setDisableActions(true)
                self.canvas.layer?.contents = image
                CATransaction.commit()
            }
        }
    }
    nonisolated private static func frame(width:Int,height:Int,force:Bool) -> CGImage? {
        guard let pixels = dao_frame(UInt32(width),UInt32(height),force ? 1 : 0) else { return nil }
        let count = width * height * 4
        let data = Data(bytesNoCopy:pixels,count:count,deallocator:.custom { address, size in
            dao_free_frame(address.assumingMemoryBound(to:UInt8.self),UInt(size))
        })
        guard let provider = CGDataProvider(data:data as CFData) else { return nil }
        return CGImage(width:width,height:height,bitsPerComponent:8,bitsPerPixel:32,bytesPerRow:width*4,
                       space:CGColorSpaceCreateDeviceRGB(),bitmapInfo:CGBitmapInfo(rawValue:CGImageAlphaInfo.noneSkipLast.rawValue),
                       provider:provider,decode:nil,shouldInterpolate:true,intent:.defaultIntent)
    }
}
