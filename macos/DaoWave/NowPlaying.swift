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

    var body: some View {
        AlbumArt(image:image,size:size)
            .task(id:item.row.flag("missing") ? nil : item.id) {
                image = nil
                guard !item.row.flag("missing") else { return }
                let key = item.id as NSString
                if let cached = Self.cache.object(forKey:key) { image = cached; return }
                guard let source = await Artwork.load(path:item.id,pixels:112), !Task.isCancelled else { return }
                let small = NSImage(cgImage:source,size:.zero)
                Self.cache.setObject(small,forKey:key,cost:source.bytesPerRow * source.height)
                image = small
            }
    }
}

private struct RecordSleeve: View {
    let image: NSImage?
    let size: CGFloat
    var body: some View {
        ZStack {
            ZStack {
                Circle().fill(AngularGradient(colors:[.black,Color(white:0.21),.black,Color(white:0.13),.black],
                                              center:.center))
                ForEach(0..<12,id:\.self) { n in
                    Circle().stroke(.white.opacity(0.10),lineWidth:0.6).padding(size*(0.025+CGFloat(n)*0.021))
                }
                Circle().fill(mint.opacity(0.72)).frame(width:size*0.35)
                Circle().fill(ink).frame(width:size*0.048)
            }.frame(width:size*0.94,height:size*0.94).offset(x:size*0.30)
            AlbumArt(image:image,size:size)
                .overlay(RoundedRectangle(cornerRadius:min(size*0.15,18)).stroke(.white.opacity(0.18),lineWidth:1))
                .shadow(color:.black.opacity(0.44),radius:18,x:3,y:12)
                .offset(x:-size*0.12)
        }.frame(width:size*1.55,height:size)
    }
}

@MainActor
struct MusicStage: View {
    @ObservedObject var player: Player
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        GeometryReader { geo in
            let compact = geo.size.height < 420
            let wide = geo.size.width >= 620 && !compact
            let edge = min(geo.size.width * (wide ? 0.30 : 0.48),geo.size.height * (wide ? 0.55 : 0.35),290)
            ZStack {
                ambience(geo.size)
                VStack(spacing:compact ? 6 : 12) {
                    HStack {
                        Label(player.mixing ? "交叉淡化中" : player.paused ? "已暂停" : "正在播放",
                              systemImage:player.paused ? "pause.fill" : "waveform")
                            .font(.system(size:12,weight:.semibold)).foregroundColor(mint)
                        Spacer()
                        Button { player.showSettings(.audio) } label: {
                            Label(player.options.mix.transition.label,systemImage:"slider.vertical.3")
                                .font(.caption).padding(.horizontal,10).padding(.vertical,6)
                                .background(Color.black.opacity(0.22),in:Capsule())
                        }.buttonStyle(.plain).help("调整衔接与响度")
                    }
                    Spacer(minLength:0)
                    if compact {
                        HStack(spacing:14) {
                            if geo.size.width >= 450 {
                                AlbumArt(image:player.cover,size:min(116,geo.size.height * 0.34))
                            }
                            words(wide:false)
                        }
                    } else if wide {
                        HStack(spacing:18) {
                            sleeve(edge)
                            words(wide:true)
                        }
                    } else {
                        sleeve(edge)
                        words(wide:false)
                    }
                    Spacer(minLength:0)
                    if geo.size.height >= 290 { nextSong }
                }.padding(compact ? 12 : 22)
                    .frame(width:geo.size.width,height:geo.size.height)
            }.frame(width:geo.size.width,height:geo.size.height).clipped()
        }
    }

    private func ambience(_ size:CGSize) -> some View {
        ZStack {
            LinearGradient(colors:[Color(red:0.08,green:0.22,blue:0.23),Color(red:0.14,green:0.10,blue:0.25),ink],
                           startPoint:.topLeading,endPoint:.bottomTrailing)
            if let image = player.cover {
                Image(nsImage:image).resizable().scaledToFill()
                    .frame(width:size.width,height:size.height).clipped()
                    .blur(radius:48).opacity(0.48)
            }
            LinearGradient(colors:[Color.black.opacity(0.14),Color.black.opacity(0.55)],startPoint:.top,endPoint:.bottom)
        }.allowsHitTesting(false)
    }

    private func sleeve(_ edge:CGFloat) -> some View {
        RecordSleeve(image:player.cover,size:edge).id(player.playing?.id)
            .transition(.opacity).animation(reduceMotion ? nil : .easeOut(duration:0.28),value:player.playing?.id)
    }

    private func words(wide:Bool) -> some View {
        VStack(alignment:wide ? .leading : .center,spacing:9) {
            Text(player.playing?.title ?? "").font(.system(size:wide ? 28 : 22,weight:.bold,design:.rounded))
                .minimumScaleFactor(0.7).lineLimit(1)
            Text([player.detail,player.playing?.album ?? ""].filter { !$0.isEmpty }.joined(separator:"  ·  "))
                .foregroundColor(.white.opacity(0.68)).font(.callout).lineLimit(1)
            if player.options.showCaptions && !player.line.isEmpty {
                Text(player.line).font(.system(size:CGFloat(player.options.captionSize),weight:.medium))
                    .lineLimit(4).minimumScaleFactor(0.65).multilineTextAlignment(wide ? .leading : .center)
                    .foregroundColor(.white).padding(.horizontal,9).padding(.vertical,6)
                    .background(Color.black.opacity(player.options.captionOpacity*0.56),in:RoundedRectangle(cornerRadius:10))
                if wide, let next = player.lyric?.next, !next.isEmpty {
                    Text(next).foregroundColor(.white.opacity(0.48)).lineLimit(2)
                }
            }
        }.frame(maxWidth:.infinity,alignment:wide ? .leading : .center)
    }

    private var nextSong: some View {
        HStack(spacing:10) {
            if let next = player.upcoming, player.loopStart == nil {
                Label("下一首",systemImage:"text.line.first.and.arrowtriangle.forward")
                    .foregroundColor(.white.opacity(0.55))
                Text(next.title).lineLimit(1)
            }
            Spacer(minLength:0)
            if !player.loudness.isEmpty { Text(player.loudness).foregroundColor(mint) }
        }.font(.caption).frame(height:18)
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
