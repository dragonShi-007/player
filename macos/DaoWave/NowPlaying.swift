import SwiftUI
import AppKit

// A continuous wave and two offset traces, drawn at the native backing scale.
struct WaveMark: View {
    var body: some View {
        Canvas { context,size in
            let w = size.width, h = size.height
            for i in 0...2 {
                let middle = h * (0.40 + CGFloat(i)*0.105)
                var wave = Path()
                wave.move(to:CGPoint(x:0.05*w,y:middle))
                wave.addCurve(to:CGPoint(x:0.47*w,y:middle-0.03*h),
                              control1:CGPoint(x:0.30*w,y:middle+0.12*h),
                              control2:CGPoint(x:0.29*w,y:middle-0.67*h))
                wave.addCurve(to:CGPoint(x:0.95*w,y:middle),
                              control1:CGPoint(x:0.64*w,y:middle+0.62*h),
                              control2:CGPoint(x:0.66*w,y:middle-0.11*h))
                context.stroke(wave,with:.linearGradient(Gradient(colors:[mint,Color.cyan,Color(red:0.60,green:0.56,blue:1)]),
                    startPoint:.zero,endPoint:CGPoint(x:w,y:h)),style:StrokeStyle(lineWidth:w*0.052,lineCap:.round))
            }
        }.accessibilityHidden(true)
    }
}

struct LibraryArt: View {
    let item: Media
    let size: CGFloat
    @State private var image: NSImage?
    private static let cache: NSCache<NSString,NSImage> = {
        let cache = NSCache<NSString,NSImage>()
        cache.countLimit = 100
        cache.totalCostLimit = 8*1024*1024
        return cache
    }()

    static func clearCache() { cache.removeAllObjects() }
    private var identity: String {
        let source = item.row.flag("missing") ? "offline" : item.row.string("artKey")
        return item.row.string("customArt") + "/" + source + "/" + item.id
    }

    var body: some View {
        AlbumArt(image:image,size:size)
            .task(id:identity) {
                image = nil
                let path = item.row.flag("missing") ? "" : item.id
                let custom = item.row.string("customArt")
                guard !path.isEmpty || !custom.isEmpty else { return }
                let key = identity as NSString
                if let cached = Self.cache.object(forKey:key) { image = cached; return }
                guard let source = await Artwork.load(path:path,custom:custom,pixels:112), !Task.isCancelled else { return }
                let small = NSImage(cgImage:source,size:.zero)
                Self.cache.setObject(small,forKey:key,cost:source.bytesPerRow * source.height)
                image = small
            }
    }
}

@MainActor
struct LibrarySpotlight: View {
    @ObservedObject var player: Player
    private var video: Media? {
        guard player.section == .video else { return nil }
        return player.videos.first { !$0.row.flag("missing") && $0.row.number("position") > 0 }
            ?? player.videos.first { !$0.row.flag("missing") }
    }
    private var song: Media? {
        guard player.section == .music else { return nil }
        return player.music.first { !$0.row.flag("missing") }
    }

    var body: some View {
        GeometryReader { geo in
            ZStack {
                LinearGradient(colors:[Color(red:0.06,green:0.20,blue:0.22),ink,Color(red:0.14,green:0.11,blue:0.24)],
                               startPoint:.topLeading,endPoint:.bottomTrailing)
                if let item = video {
                    VideoPoster(item:item,enabled:true,large:true).id(item.id)
                        .frame(width:geo.size.width,height:geo.size.height).clipped()
                    LinearGradient(colors:[Color.black.opacity(0.03),.black.opacity(0.86)],startPoint:.top,endPoint:.bottom)
                    VStack(alignment:.leading,spacing:14) {
                        Spacer()
                        Text(item.row.number("position") > 0 ? "继续观看" : "视频库")
                            .font(.callout.weight(.medium)).foregroundColor(mint)
                        Text(item.title).font(.system(size:28,weight:.bold)).lineLimit(2).minimumScaleFactor(0.72)
                        HStack {
                            Button { player.play(item,queue:player.videos.filter { !$0.row.flag("missing") }) } label: {
                                Label("播放",systemImage:"play.fill").font(.headline).padding(.horizontal,20).padding(.vertical,10)
                                    .foregroundColor(ink).background(mint,in:Capsule())
                            }.buttonStyle(.plain)
                            Text(item.summary).monospacedDigit().foregroundColor(.white.opacity(0.75))
                        }
                    }.padding(26).frame(maxWidth:.infinity,alignment:.leading)
                } else {
                    empty(geo.size)
                }
            }.frame(width:geo.size.width,height:geo.size.height).clipped()
        }
    }

    private func empty(_ size:CGSize) -> some View {
        VStack(spacing:16) {
            WaveMark().frame(width:min(size.width*0.36,size.height*0.35),height:min(130,size.height*0.32))
            Text(player.section == .vault ? "隐私库" : player.section == .ai ? "本地 AI" : "DaoWave")
                .font(.system(size:26,weight:.bold,design:.rounded))
            if let item = song {
                Button { player.play(item,queue:player.music.filter { !$0.row.flag("missing") }) } label: {
                    Label("播放音乐",systemImage:"play.fill")
                }.buttonStyle(.borderedProminent).tint(mint).foregroundColor(ink)
            } else if player.section == .music || player.section == .video {
                Text(player.section == .music ? "添加本地音乐，开始聆听" : "移入本地视频，开始观看")
                    .foregroundColor(.secondary)
                Button(player.section == .music ? "添加音乐" : "移入视频") { player.pick(musicOnly:player.section == .music) }
                    .buttonStyle(.borderedProminent).tint(mint).foregroundColor(ink)
            } else {
                Text(player.section == .ai ? "语音识别与翻译在本机完成" : "画面与字幕仅在解锁后显示")
                    .foregroundColor(.secondary)
            }
        }
    }
}
