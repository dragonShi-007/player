import AppKit
import QuartzCore

// Fallback for unavailable Cocoa output and for opt-in AVKit sample buffers.
// Never queue another draw until the previous frame has reached the layer.
@MainActor
final class FrameRenderer {
    private let canvas: NSView
    private let size: CGSize
    private var timer: Timer?
    private var waiting = false
    private var previous = CGSize.zero
    weak var picture: SystemPicture? {
        didSet { buffers = picture == nil ? nil : PictureFrames() }
    }
    private var buffers: PictureFrames?
    var paused = false { didSet { picture?.update(paused:paused) } }

    init(canvas:NSView, width:Double, height:Double) {
        self.canvas = canvas
        size = CGSize(width:width,height:height)
        canvas.wantsLayer = true
        canvas.layer?.contentsGravity = .resizeAspect
        timer = Timer.scheduledTimer(withTimeInterval:1.0/60, repeats:true) { [weak self] _ in
            DispatchQueue.main.async { self?.draw() }
        }
    }
    func stop() {
        timer?.invalidate()
        timer = nil
        canvas.layer?.contents = nil
    }
    func redraw() {
        previous = .zero
        draw()
    }
    private func draw() {
        guard !waiting, size.width > 0, size.height > 0 else { return }
        let target = picture
        guard target != nil || (canvas.window?.isMiniaturized == false && canvas.window?.isVisible == true) else { return }
        let bounds = canvas.convertToBacking(canvas.bounds)
        let ratio = target == nil
            ? min(1,min(3840,bounds.width)/size.width,min(2160,bounds.height)/size.height)
            : min(1,1280/size.width,720/size.height)
        let width = Int(size.width * ratio), height = Int(size.height * ratio)
        guard width > 0, height > 0 else { return }
        let current = CGSize(width:width,height:height)
        let force = current != previous
        if !force && paused { return }
        previous = current
        waiting = true
        let caption = target?.caption ?? ""
        let pool = buffers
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
