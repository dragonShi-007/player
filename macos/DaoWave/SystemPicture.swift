import AppKit
import AVKit
import AVFoundation
import CoreMedia
import QuartzCore
import CoreText
import CoreVideo

// AVKit accepts sample buffers, while mpv's direct Cocoa surface cannot be
// sampled. The optional canvas renderer supplies frames from the same decoder.
// Never capture the screen, launch a second player, or accept vault frames.
@MainActor
final class SystemPicture: NSObject, AVPictureInPictureControllerDelegate, AVPictureInPictureSampleBufferPlaybackDelegate {
    private weak var player: Player?
    private let layer = AVSampleBufferDisplayLayer()
    private var controller: AVPictureInPictureController?
    private var observation: NSKeyValueObservation?
    private var timeout: DispatchWorkItem?
    private var renderSize = CGSize(width:1280,height:720)
    var ready: Bool { layer.status == .failed || layer.isReadyForMoreMediaData }
    var preferredSize: CGSize { renderSize }
    private var started = false
    private var requested = false
    private var paused: Bool?
    private var finished: ((Bool) -> Void)?

    func start(_ player:Player, finished:@escaping (Bool) -> Void) {
        guard player.playing?.kind == "video", let renderer = player.renderer,
              let host = player.canvas.layer, AVPictureInPictureController.isPictureInPictureSupported()
        else { finished(true); return }
        self.player = player
        self.finished = finished
        layer.frame = host.bounds
        layer.autoresizingMask = [.layerWidthSizable,.layerHeightSizable]
        layer.videoGravity = .resizeAspect
        host.addSublayer(layer)
        let source = AVPictureInPictureController.ContentSource(sampleBufferDisplayLayer:layer,playbackDelegate:self)
        let pip = AVPictureInPictureController(contentSource:source)
        controller = pip
        pip.delegate = self
        observation = pip.observe(\.isPictureInPicturePossible,options:[.initial,.new]) { [weak self] _,_ in
            DispatchQueue.main.async { self?.beginIfReady() }
        }
        let work = DispatchWorkItem { [weak self] in
            guard let self = self, !self.started else { return }
            self.finished?(true)
        }
        timeout = work
        DispatchQueue.main.asyncAfter(deadline:.now()+4,execute:work)
        renderer.picture = self
        player.picture = true
        renderer.redraw()
    }

    private func beginIfReady() {
        guard let pip = controller, !requested, pip.isPictureInPicturePossible,
              player?.playing?.kind == "video" else { return }
        requested = true
        pip.startPictureInPicture()
    }

    func dismiss() {
        finished = nil
        timeout?.cancel()
        observation = nil
        if let pip = controller {
            pip.delegate = nil
            if requested { pip.stopPictureInPicture() }
            pip.contentSource = nil
        }
        controller = nil
        layer.flushAndRemoveImage()
        layer.removeFromSuperlayer()
        if let p = player, p.renderer?.picture === self {
            p.renderer?.picture = nil
            p.picture = false
            p.renderer?.redraw()
        }
        player = nil
    }

    var caption: String {
        guard let p = player, p.playing?.kind == "video", p.options.showCaptions else { return "" }
        return String(p.line.prefix(480))
    }
    func enqueue(_ sample:CMSampleBuffer?) {
        guard player?.playing?.kind == "video", controller != nil else { return }
        guard let sample = sample, layer.status != .failed else { finished?(true); return }
        if layer.isReadyForMoreMediaData { layer.enqueue(sample) }
        beginIfReady()
    }

    func update(paused:Bool) {
        guard self.paused != paused else { return }
        self.paused = paused
        controller?.invalidatePlaybackState()
    }
    func pictureInPictureControllerDidStartPictureInPicture(_ pip:AVPictureInPictureController) {
        started = true
        timeout?.cancel()
    }
    func pictureInPictureController(_ pip:AVPictureInPictureController,failedToStartPictureInPictureWithError error:Error) {
        finished?(true)
    }
    func pictureInPictureControllerDidStopPictureInPicture(_ pip:AVPictureInPictureController) { finished?(false) }
    func pictureInPictureController(_ pip:AVPictureInPictureController,
        restoreUserInterfaceForPictureInPictureStopWithCompletionHandler complete:@escaping (Bool) -> Void) {
        player?.floating?.showWindow()
        complete(true)
    }
    func pictureInPictureController(_ pip:AVPictureInPictureController,setPlaying playing:Bool) {
        guard player?.playing?.kind == "video" else { return }
        player?.control("pause",!playing)
    }
    func pictureInPictureControllerTimeRangeForPlayback(_ pip:AVPictureInPictureController) -> CMTimeRange {
        let now = CMClockGetTime(CMClockGetHostTimeClock())
        let position = CMTime(seconds:player?.timeline.position ?? 0,preferredTimescale:600)
        let duration = CMTime(seconds:player?.duration ?? 0,preferredTimescale:600)
        return CMTimeRange(start:CMTimeSubtract(now,position),duration:duration)
    }
    func pictureInPictureControllerIsPlaybackPaused(_ pip:AVPictureInPictureController) -> Bool {
        player?.paused ?? true
    }
    func pictureInPictureController(_ pip:AVPictureInPictureController,didTransitionToRenderSize size:CMVideoDimensions) {
        guard size.width > 0, size.height > 0 else { return }
        renderSize = CGSize(width:min(1280,max(320,Int(size.width))),height:min(720,max(180,Int(size.height))))
        player?.renderer?.redraw()
    }
    func pictureInPictureController(_ pip:AVPictureInPictureController,skipByInterval interval:CMTime,
                                    completion complete:@escaping () -> Void) {
        defer { complete() }
        guard let p = player, p.playing?.kind == "video", interval.seconds.isFinite else { return }
        p.control("seek",min(p.duration,max(0,p.timeline.position + interval.seconds)))
    }
}

// Accessed only on Bridge.worker. Bound the IOSurface pool and drop frames
// under backpressure instead of accumulating pixel buffers on the main queue.
final class PictureFrames {
    private var pool: CVPixelBufferPool?
    private let allocationLimit = [kCVPixelBufferPoolAllocationThresholdKey as String:5] as CFDictionary
    private var size = CGSize.zero
    func acquire(width:Int,height:Int,hdr:Bool) -> CVPixelBuffer? {
        let current = CGSize(width:width,height:height)
        if size != current || pool == nil {
            size = current
            let attributes: [String:Any] = [
                kCVPixelBufferPixelFormatTypeKey as String:hdr ? kCVPixelFormatType_64RGBAHalf : kCVPixelFormatType_32BGRA,
                kCVPixelBufferMetalCompatibilityKey as String:true,
                kCVPixelBufferWidthKey as String:width,kCVPixelBufferHeightKey as String:height,
                kCVPixelBufferIOSurfacePropertiesKey as String:[:] as [String:Any]
            ]
            guard CVPixelBufferPoolCreate(nil,nil,attributes as CFDictionary,&pool) == kCVReturnSuccess else { return nil }
        }
        var buffer: CVPixelBuffer?
        guard let pool = pool,
              CVPixelBufferPoolCreatePixelBufferWithAuxAttributes(nil,pool,allocationLimit,&buffer) == kCVReturnSuccess,
              let buffer = buffer else { return nil }
        return buffer
    }
    func make(_ image:CGImage,caption:String) -> CMSampleBuffer? {
        guard let buffer = acquire(width:image.width,height:image.height,hdr:false) else { return nil }
        return sample(buffer,caption:caption,image:image)
    }
    func sample(_ buffer:CVPixelBuffer,caption:String,image:CGImage? = nil) -> CMSampleBuffer? {
        if image != nil || !caption.isEmpty {
            guard CVPixelBufferLockBaseAddress(buffer,[]) == kCVReturnSuccess else { return nil }
            let width = Int(size.width), height = Int(size.height)
            defer { CVPixelBufferUnlockBaseAddress(buffer,[]) }
            let flags = CGBitmapInfo.byteOrder32Little.rawValue | CGImageAlphaInfo.premultipliedFirst.rawValue
            guard let ctx = CGContext(data:CVPixelBufferGetBaseAddress(buffer),width:width,height:height,
                bitsPerComponent:8,bytesPerRow:CVPixelBufferGetBytesPerRow(buffer),space:CGColorSpaceCreateDeviceRGB(),
                bitmapInfo:flags) else { return nil }
            if let image = image { ctx.draw(image,in:CGRect(origin:.zero,size:size)) }
            if !caption.isEmpty { draw(caption,in:ctx) }
        }
        var format: CMVideoFormatDescription?
        guard CMVideoFormatDescriptionCreateForImageBuffer(allocator:nil,imageBuffer:buffer,
            formatDescriptionOut:&format) == noErr, let format = format else { return nil }
        var timing = CMSampleTimingInfo(duration:.invalid,presentationTimeStamp:CMClockGetTime(CMClockGetHostTimeClock()),
                                        decodeTimeStamp:.invalid)
        var sample: CMSampleBuffer?
        guard CMSampleBufferCreateReadyWithImageBuffer(allocator:nil,imageBuffer:buffer,formatDescription:format,
            sampleTiming:&timing,sampleBufferOut:&sample) == noErr else { return nil }
        return sample
    }

    private func draw(_ text:String,in context:CGContext) {
        let point = min(size.width/26,size.height/19)
        let font = CTFontCreateWithName("Helvetica" as CFString,point,nil)
        let attributes: [NSAttributedString.Key:Any] = [.font:font,.foregroundColor:CGColor(gray:1,alpha:1)]
        var y = size.height * 0.094
        for row in text.split(separator:"\n").prefix(4).reversed() {
            let line = CTLineCreateWithAttributedString(NSAttributedString(string:String(row),attributes:attributes))
            let length = CGFloat(CTLineGetTypographicBounds(line,nil,nil,nil))
            let scale = min(1,size.width*0.92/max(1,length))
            context.saveGState()
            context.translateBy(x:(size.width-length*scale)/2,y:y)
            context.scaleBy(x:scale,y:scale)
            context.setFillColor(CGColor(gray:0,alpha:0.68))
            context.fill(CGRect(x:-6,y:-point*0.32,width:length+12,height:point*1.32))
            context.textPosition = .zero
            CTLineDraw(line,context)
            context.restoreGState()
            y += point*1.33
        }
    }
}
