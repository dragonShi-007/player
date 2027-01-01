import AppKit
import Metal
import CoreVideo
import QuartzCore

// The GL render API and Metal share a CVPixelBuffer. Only Metal owns
// presentation. Do not put a drawable in the mpv thread's request queue.
final class MetalOutput {
    let layer = CAMetalLayer()
    let hdr: Bool
    let pool = PictureFrames()
    private let queue: MTLCommandQueue
    private let cache: CVMetalTextureCache
    private var lastLayout: (CGRect,CGSize,Bool)?

    @MainActor
    init?(canvas:NSView,hdr:Bool) {
        var textures: CVMetalTextureCache?
        guard let device = MTLCreateSystemDefaultDevice(), let commands = device.makeCommandQueue(),
              CVMetalTextureCacheCreate(nil,nil,device,nil,&textures) == kCVReturnSuccess,
              let textures = textures else { return nil }
        queue = commands
        cache = textures
        self.hdr = hdr
        layer.device = device
        layer.framebufferOnly = false
        layer.isOpaque = true
        layer.pixelFormat = hdr ? .rgba16Float : .bgra8Unorm
        layer.colorspace = CGColorSpace(name:hdr ? CGColorSpace.itur_2100_PQ : CGColorSpace.sRGB)
        layer.wantsExtendedDynamicRangeContent = hdr
        canvas.layer?.addSublayer(layer)
    }

    @MainActor
    func layout(_ bounds:CGRect,pixels:CGSize,hidden:Bool) {
        let geometry = (bounds,pixels,hidden)
        guard lastLayout.map({ $0 == geometry }) != true else { return }
        lastLayout = geometry
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        layer.isHidden = hidden
        if !hidden {
            let scale = min(bounds.width/pixels.width,bounds.height/pixels.height)
            let size = CGSize(width:pixels.width*scale,height:pixels.height*scale)
            layer.frame = CGRect(x:bounds.midX-size.width/2,y:bounds.midY-size.height/2,width:size.width,height:size.height)
            if layer.drawableSize != pixels { layer.drawableSize = pixels }
        }
        CATransaction.commit()
    }

    // Off the main thread. A drawable may be unavailable while resizing.
    func present(_ buffer:CVPixelBuffer) -> Bool {
        let w = CVPixelBufferGetWidth(buffer), h = CVPixelBufferGetHeight(buffer)
        var ref: CVMetalTexture?
        guard CVMetalTextureCacheCreateTextureFromImage(nil,cache,buffer,nil,layer.pixelFormat,w,h,0,&ref) == kCVReturnSuccess,
              let ref = ref, let source = CVMetalTextureGetTexture(ref),
              let commands = queue.makeCommandBuffer() else { return false }
        guard let drawable = layer.nextDrawable(), drawable.texture.width == w, drawable.texture.height == h,
              let blit = commands.makeBlitCommandEncoder() else { return false }
        blit.copy(from:source,sourceSlice:0,sourceLevel:0,sourceOrigin:MTLOrigin(x:0,y:0,z:0),
                  sourceSize:MTLSize(width:w,height:h,depth:1),to:drawable.texture,destinationSlice:0,
                  destinationLevel:0,destinationOrigin:MTLOrigin(x:0,y:0,z:0))
        blit.endEncoding()
        commands.addCompletedHandler { _ in withExtendedLifetime((ref,buffer)) {} }
        commands.present(drawable)
        commands.commit()
        return true
    }
}
