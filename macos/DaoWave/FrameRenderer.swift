import AppKit
import QuartzCore

// Used only when the bundled mpv lacks an embedded Cocoa video output.
// Never queue another draw until the previous frame has reached the layer.
@MainActor
final class FrameRenderer {
    private let canvas: NSView
    private let size: CGSize
    private var timer: Timer?
    private var waiting = false
    private var previous = CGSize.zero
    var paused = false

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
        guard !waiting, size.width > 0, size.height > 0, canvas.window?.isMiniaturized == false else { return }
        let bounds = canvas.convertToBacking(canvas.bounds)
        let ratio = min(1, min(3840,bounds.width)/size.width, min(2160,bounds.height)/size.height)
        let width = Int(size.width * ratio), height = Int(size.height * ratio)
        guard width > 0, height > 0 else { return }
        let current = CGSize(width:width,height:height)
        let force = current != previous
        if !force && paused { return }
        previous = current
        waiting = true
        Bridge.worker.async { [weak self] in
            let image = Self.frame(width:width,height:height,force:force)
            DispatchQueue.main.async { [weak self] in
                guard let self = self, self.timer != nil else { return }
                self.waiting = false
                guard let image = image else { return }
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
