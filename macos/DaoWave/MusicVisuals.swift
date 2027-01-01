import SwiftUI
import AppKit

// Quantize a tiny sRGB thumbnail once per cover. Saturated midtones have
// more influence than a white border or black letterboxing.
struct CoverColors {
    var primary = Color(red:0.08,green:0.56,blue:0.53)
    var secondary = Color(red:0.41,green:0.29,blue:0.78)
    var accent = mint

    init(image:NSImage? = nil) {
        guard let cg = image?.cgImage(forProposedRect:nil,context:nil,hints:nil),
              let space = CGColorSpace(name:CGColorSpace.sRGB),
              let context = CGContext(data:nil,width:24,height:24,bitsPerComponent:8,bytesPerRow:96,
                    space:space,bitmapInfo:CGImageAlphaInfo.premultipliedLast.rawValue) else { return }
        context.interpolationQuality = .medium
        context.draw(cg,in:CGRect(x:0,y:0,width:24,height:24))
        guard let pixels = context.data?.assumingMemoryBound(to:UInt8.self) else { return }
        defer { withExtendedLifetime(context) {} }
        var weights = [Double](repeating:0,count:24)
        for i in stride(from:0,to:24*24*4,by:4) {
            let r = Double(pixels[i])/255, g = Double(pixels[i+1])/255, b = Double(pixels[i+2])/255
            let hi = max(r,g,b), lo = min(r,g,b), delta = hi-lo
            guard delta > 0.08, hi > 0.13 else { continue }
            let hue: Double
            if hi == r { hue = (g-b)/delta }
            else if hi == g { hue = 2+(b-r)/delta }
            else { hue = 4+(r-g)/delta }
            weights[Int(((hue+6)*4).rounded())%24] += delta
        }
        guard let a = weights.indices.max(by:{ weights[$0] < weights[$1] }), weights[a] > 0 else { return }
        let candidates = weights.indices.filter { abs($0-a) >= 4 && abs($0-a) <= 20 }
        let b = candidates.max { weights[$0] < weights[$1] } ?? a
        let second = weights[b] > weights[a]*0.075 ? b : (a+5)%24
        primary = Color(hue:Double(a)/24,saturation:0.79,brightness:0.73)
        secondary = Color(hue:Double(second)/24,saturation:0.73,brightness:0.65)
        accent = Color(hue:Double(a)/24,saturation:0.35,brightness:1)
    }
}

@MainActor
struct MusicBackdrop: View {
    let palette: CoverColors
    let active: Bool
    @ObservedObject var timeline: Timeline
    @State private var held = 0.0

    var body: some View {
        TimelineView(.animation(minimumInterval:1.0/12,paused:!active)) { _ in
            let t = active ? timeline.estimate(paused:false) : held
            GeometryReader { geo in
                let radius = max(geo.size.width,geo.size.height)*0.84
                ZStack {
                    ink
                    RadialGradient(colors:[palette.primary.opacity(0.74),.clear],
                        center:UnitPoint(x:0.20+0.19*cos(t*0.12),y:0.28+0.21*sin(t*0.17)),
                        startRadius:0,endRadius:radius)
                    RadialGradient(colors:[palette.secondary.opacity(0.72),.clear],
                        center:UnitPoint(x:0.83+0.12*sin(t*0.16),y:0.62+0.22*cos(t*0.13)),
                        startRadius:0,endRadius:radius)
                    LinearGradient(colors:[.black.opacity(0.08),.black.opacity(0.54)],
                                   startPoint:.top,endPoint:.bottom)
                }
            }
        }.onChange(of:active) { if !$0 { held = timeline.position } }
            .allowsHitTesting(false).accessibilityHidden(true)
    }
}

@MainActor
struct Turntable: View {
    let image: NSImage?
    let edge: CGFloat
    let accent: Color
    let active: Bool
    @ObservedObject var timeline: Timeline
    @State private var held = 0.0

    var body: some View {
        ZStack {
            Circle().fill(AngularGradient(colors:[.black,Color(white:0.18),.black,Color(white:0.08),
                .black,Color(white:0.23),.black],center:.center))
                .shadow(color:.black.opacity(0.45),radius:edge*0.09,y:edge*0.05)
            Canvas { context,size in
                for i in 0..<16 {
                    let inset = size.width * (0.012+CGFloat(i)*0.009)
                    let bounds = CGRect(origin:.zero,size:size).insetBy(dx:inset,dy:inset)
                    context.stroke(Path(ellipseIn:bounds),with:.color(.white.opacity(i%4 == 0 ? 0.15 : 0.07)),lineWidth:0.65)
                }
            }
            TimelineView(.animation(minimumInterval:1.0/60,paused:!active)) { _ in
                let t = active ? timeline.estimate(paused:false) : held
                ZStack {
                    if let image = image {
                        Image(nsImage:image).resizable().scaledToFill()
                            .frame(width:edge*0.70,height:edge*0.70).clipShape(Circle())
                    } else {
                        Circle().fill(LinearGradient(colors:[accent.opacity(0.70),ink],
                            startPoint:.topLeading,endPoint:.bottomTrailing)).frame(width:edge*0.70)
                        WaveMark().frame(width:edge*0.34,height:edge*0.26).offset(y:-edge*0.13)
                    }
                    Circle().stroke(.white.opacity(0.25),lineWidth:1).frame(width:edge*0.70)
                    Circle().fill(accent).frame(width:edge*0.021).offset(y:-edge*0.44)
                }.frame(width:edge,height:edge)
                    .rotationEffect(.degrees(t*15))
            }
            Circle().fill(ink).frame(width:edge*0.065)
                .overlay(Circle().stroke(.white.opacity(0.40),lineWidth:1))
            Circle().stroke(.white.opacity(0.20),lineWidth:1)
        }.frame(width:edge,height:edge)
            .onChange(of:active) { if !$0 { held = timeline.position } }
            .accessibilityHidden(true)
    }
}

enum ListeningTheme: String, CaseIterable {
    case vinyl = "流光黑胶", midnight = "午夜封面", amber = "琥珀唱片"
    func colors(_ cover:CoverColors) -> CoverColors {
        var result = cover
        switch self {
        case .vinyl: break
        case .midnight:
            result.primary = Color(red:0.13,green:0.25,blue:0.48)
            result.secondary = Color(red:0.15,green:0.09,blue:0.30)
            result.accent = Color(red:0.61,green:0.82,blue:1)
        case .amber:
            result.primary = Color(red:0.68,green:0.30,blue:0.10)
            result.secondary = Color(red:0.43,green:0.12,blue:0.18)
            result.accent = Color(red:1,green:0.82,blue:0.55)
        }
        return result
    }
}

enum SpectrumStyle: String, CaseIterable {
    case bars = "镜像柱", curve = "频率曲线", dots = "点阵"

    fileprivate func drawRing(in context:inout GraphicsContext,size:CGSize,accent:Color,values:[Float]?) {
        let radius = min(size.width,size.height)/2
        guard radius > 0 else { return }
        context.translateBy(x:size.width/2,y:size.height/2)
        let inner = radius * SpectrumRing.innerFraction
        let length = radius * 0.18
        // One batched path per frame. A radial ramp lights the peaks without
        // allocating a new Path and issuing a draw call for every spoke.
        var path = Path()
        let step = length / 7
        for spoke in SpectrumRing.spokes {
            let level = spoke.level(values)
            let distance = radius * 0.014 + level * length
            switch self {
            case .bars:
                path.move(to:spoke.point(inner))
                path.addLine(to:spoke.point(inner + distance))
            case .dots:
                path.move(to:spoke.point(inner + step * 0.5))
                path.addLine(to:spoke.point(inner + step * 0.75 + length * level * 0.82))
            case .curve:
                let tip = spoke.point(inner + distance)
                if path.isEmpty { path.move(to:tip) }
                else { path.addLine(to:tip) }
            }
        }
        if self == .curve {
            path.closeSubpath()
            context.stroke(path,with:.color(accent),style:StrokeStyle(lineWidth:min(2,radius*0.016),lineJoin:.round))
        } else {
            let paint = GraphicsContext.Shading.radialGradient(
                Gradient(colors:[accent.opacity(0.46),accent]),center:.zero,
                startRadius:inner,endRadius:inner+length*0.85)
            let width = self == .bars ? max(0.65,radius*0.009) : max(0.8,radius*0.016)
            let dash: [CGFloat] = self == .dots ? [0.01,max(0.01,step-0.01)] : []
            context.stroke(path,with:paint,style:StrokeStyle(lineWidth:width,lineCap:.round,dash:dash))
        }
    }

    fileprivate func drawStrip(in context:inout GraphicsContext,size:CGSize,accent:Color,values:[Float]?) {
        let width = size.width/CGFloat(SpectrumBlock.bands)
        guard width > 0, size.height > 0 else { return }
        var path = Path()
        var previous = CGPoint.zero
        let step = size.height/7
        for i in 0..<SpectrumBlock.bands {
            let level = CGFloat(values?[i] ?? 0)
            let height = max(2,size.height*level)
            let x = width*(CGFloat(i)+0.5)
            switch self {
            case .bars:
                let box = CGRect(x:x-width*0.28,y:(size.height-height)/2,width:max(1,width*0.56),height:height)
                path.addPath(Path(roundedRect:box,cornerRadius:width*0.28))
            case .dots:
                path.move(to:CGPoint(x:x,y:size.height-step*0.5))
                path.addLine(to:CGPoint(x:x,y:size.height-step*0.75-size.height*level*0.82))
            case .curve:
                let point = CGPoint(x:x,y:max(1,size.height-height))
                if i == 0 { path.move(to:point) }
                else {
                    let mid = (previous.x+x)/2
                    path.addCurve(to:point,control1:CGPoint(x:mid,y:previous.y),control2:CGPoint(x:mid,y:point.y))
                }
                previous = point
            }
        }
        switch self {
        case .bars: context.fill(path,with:.color(accent.opacity(0.84)))
        case .curve: context.stroke(path,with:.color(accent),lineWidth:2)
        case .dots:
            let stroke = StrokeStyle(lineWidth:min(width*0.68,step*0.74),lineCap:.round,dash:[0.01,max(0.01,step-0.01)])
            context.stroke(path,with:.color(accent),style:stroke)
        }
    }
}

@MainActor
struct MusicSpectrum: View {
    let path: String
    let style: SpectrumStyle
    let radial: Bool
    let active: Bool
    let accent: Color
    @ObservedObject var timeline: Timeline
    @State private var reader: SpectrumReader?
    @State private var block: SpectrumBlock?
    @State private var preview: SpectrumBlock?
    @State private var window: Int?
    @State private var unavailable = false

    private var desired: Int {
        guard active && !timeline.scrubbing else { return -1 }
        return SpectrumBlock.window(at:timeline.position,current:window)
    }

    var body: some View {
        let running = active && !timeline.scrubbing
        return TimelineView(.animation(minimumInterval:1.0/60,paused:!running || (block == nil && preview == nil))) { _ in
            let time = timeline.estimate(paused:!running)
            let values = block?.levels(at:time) ?? preview?.levels(at:time)
            Canvas(rendersAsynchronously:true) { [radial,style,accent] context,size in
                if radial { style.drawRing(in:&context,size:size,accent:accent,values:values) }
                else { style.drawStrip(in:&context,size:size,accent:accent,values:values) }
            }
        }.onAppear { load(desired) }
            .onChange(of:desired) { load($0) }
            .onDisappear { reader?.cancel(); reader = nil; block = nil; preview = nil; window = nil }
            .help(unavailable ? "无法读取当前音频频谱" : "原曲频谱")
            .accessibilityHidden(true)
    }

    private func load(_ start:Int) {
        reader?.cancel()
        reader = nil
        preview = nil
        guard start >= 0 else { return }
        window = start
        guard block?.start != start else { return }
        let source = SpectrumReader()
        reader = source
        source.read(path:path,start:start,preview:{ first in
            guard reader === source else { return }
            preview = first
        }) { result in
            guard reader === source else { return }
            preview = nil
            block = result
            unavailable = result == nil
            reader = nil
        }
    }
}
