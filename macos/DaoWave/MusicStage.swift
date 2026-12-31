import SwiftUI
import AppKit

@MainActor
struct MusicStage: View {
    @ObservedObject var player: Player
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @AppStorage("DaoWave.music.motion") private var motion = true
    @AppStorage("DaoWave.music.spectrum") private var spectrum = true
    @AppStorage("DaoWave.music.karaoke") private var karaoke = true
    @AppStorage("DaoWave.music.theme") private var theme = ListeningTheme.vinyl
    @AppStorage("DaoWave.music.trace") private var trace = SpectrumStyle.bars
    @State private var artworkPalette = CoverColors()
    private var palette: CoverColors { theme.colors(artworkPalette) }

    private var moving: Bool { motion && !reduceMotion && !player.paused && player.stageVisible }
    private var hasLyrics: Bool { player.options.showCaptions && !player.cues.isEmpty }
    private var focus: Bool { player.musicFocus }
    private var showStrip: Bool { spectrum && theme == .midnight }

    var body: some View {
        GeometryReader { geo in
            let w = geo.size.width, h = geo.size.height
            let wide = w >= 615 && h >= 325
            let inset: CGFloat = focus ? min(64,w*0.045) : (w < 420 ? 12 : 21)
            ZStack {
                MusicBackdrop(palette:palette,active:moving,timeline:player.timeline,speed:player.speed)
                VStack(spacing:focus ? 22 : 10) {
                    header(width:w)
                    if wide {
                        columns(width:w,height:h)
                    } else {
                        stack(width:w,height:h)
                    }
                    if h >= 305 { nextSong }
                }.padding(.horizontal,inset).padding(.vertical,inset*0.85)
                    .frame(width:w,height:h)
            }.frame(width:w,height:h).clipped()
        }.onAppear { artworkPalette = CoverColors(image:player.cover) }
            .onChange(of:player.cover) { image in
                withAnimation(reduceMotion ? nil : .easeInOut(duration:0.65)) {
                    artworkPalette = CoverColors(image:image)
                }
            }
    }

    private func header(width:CGFloat) -> some View {
        HStack(spacing:width < 410 ? 10 : 17) {
            Image(systemName:player.paused ? "pause.fill" : "waveform")
                .foregroundColor(palette.accent)
            if width > 365 {
                Text(player.mixing ? "交叉淡化中" : player.paused ? "已暂停" : "正在播放")
                    .font(.caption.weight(.semibold)).lineLimit(1)
            }
            Spacer(minLength:2)
            if let item = player.playing {
                let selected = player.picks.favorites.contains(item.id)
                Button { player.favorite(item) } label: {
                    Image(systemName:selected ? "heart.fill" : "heart")
                        .foregroundColor(selected ? palette.accent : .white)
                }.help(selected ? "取消收藏" : "收藏歌曲")
            }
            Button { player.toggleQueue() } label: {
                Image(systemName:"text.badge.plus").foregroundColor(player.queueShown ? palette.accent : .white)
            }.help("播放队列 ⌘K")
            Menu {
                Picker("播放主题",selection:$theme) {
                    ForEach(ListeningTheme.allCases,id:\.self) { Text($0.rawValue).tag($0) }
                }
                Picker("频谱样式",selection:$trace) {
                    ForEach(SpectrumStyle.allCases,id:\.self) { style in
                        Text(theme != .midnight && style == .bars ? "环形音柱" : style.rawValue).tag(style)
                    }
                }.disabled(!spectrum)
                Toggle("唱片旋转与流动背景",isOn:$motion)
                Toggle("原曲频谱",isOn:$spectrum)
                Toggle("显示歌词",isOn:$player.options.showCaptions)
                Toggle("KTV 逐字高亮",isOn:$karaoke)
                Divider()
                Button("音效与歌曲衔接…") { player.showSettings(.audio) }
                Button("切换桌面歌词") { player.floating?.toggleLyrics() }
                if player.lyricsVisible { Toggle("桌面歌词鼠标穿透",isOn:$player.lyricsPassThrough) }
                Button("识别歌词") { player.runTask() }
            } label: { Image(systemName:"slider.horizontal.3") }
                .fixedSize().help("音乐显示与播放设置")
            Button { player.dock.window?.toggleFullScreen(nil) } label: {
                Image(systemName:focus ? "arrow.down.right.and.arrow.up.left" : "arrow.up.left.and.arrow.down.right")
            }.help(focus ? "退出全屏" : "全屏听歌")
        }.buttonStyle(.plain).font(.system(size:focus ? 18 : 14,weight:.medium))
    }

    private func columns(width:CGFloat,height:CGFloat) -> some View {
        let edge = min(width*(focus ? 0.32 : 0.36),height*0.52,focus ? 446 : 320)
        return HStack(spacing:width*0.052) {
            VStack(spacing:focus ? 32 : 16) {
                disc(edge,limit:min(width*0.40,height*0.65))
                if showStrip { visualizer.frame(width:edge*0.90,height:focus ? 52 : 30) }
            }.frame(maxWidth:width*0.40)
            VStack(alignment:.leading,spacing:focus ? 22 : 12) {
                metadata(centered:false)
                if hasLyrics { lyrics(centered:false) }
                else { emptyLyrics }
            }.frame(maxWidth:.infinity,alignment:.leading)
        }.frame(maxWidth:.infinity,maxHeight:.infinity)
    }

    private func stack(width:CGFloat,height:CGFloat) -> some View {
        let compact = height < 432
        let edge = min(width*0.60,height*(hasLyrics ? 0.33 : 0.46),255)
        return VStack(spacing:compact ? 8 : 13) {
            if compact {
                HStack(spacing:15) {
                    if height > 246 && width > 260 {
                        disc(min(98,height*0.255,width*0.26),limit:width*0.32)
                    }
                    VStack(alignment:.leading,spacing:6) {
                        metadata(centered:false)
                        if showStrip && height > 272 { visualizer.frame(height:20) }
                    }
                }
            } else {
                disc(edge,limit:min(width*0.74,edge+39))
                metadata(centered:true)
                if showStrip { visualizer.frame(maxWidth:230).frame(height:26) }
            }
            if hasLyrics { lyrics(centered:true) }
            else if height >= 246 { emptyLyrics }
        }.frame(maxWidth:.infinity,maxHeight:.infinity)
    }

    @ViewBuilder
    private func disc(_ edge:CGFloat,limit:CGFloat) -> some View {
        if theme == .midnight {
            AlbumArt(image:player.cover,size:edge)
                .clipShape(RoundedRectangle(cornerRadius:edge*0.075,style:.continuous))
                .overlay(RoundedRectangle(cornerRadius:edge*0.075).stroke(.white.opacity(0.2)))
                .shadow(color:palette.primary.opacity(0.65),radius:edge*0.12,y:edge*0.06)
        } else {
            // Reserve space for the loudest peaks so they never overlap lyrics.
            let diameter = min(edge / SpectrumRing.discFraction,limit)
            let record = spectrum ? diameter * SpectrumRing.discFraction : edge
            ZStack {
                Turntable(image:player.cover,edge:record,accent:palette.accent,active:moving,
                          speed:player.speed,timeline:player.timeline)
                if spectrum { visualizer.frame(width:diameter,height:diameter) }
            }
        }
    }
    private var visualizer: some View {
        MusicSpectrum(path:player.playing?.id ?? "",style:trace,radial:theme != .midnight,
                      active:player.stageVisible && !player.paused,speed:player.speed,
                      accent:palette.accent,timeline:player.timeline)
            .id(player.playing?.id)
    }
    private func lyrics(centered:Bool) -> some View {
        RollingLyrics(player:player,centered:centered,highlight:karaoke,accent:palette.accent)
            .id(player.playing?.id)
    }
    private var emptyLyrics: some View {
        Group {
            if player.options.showCaptions {
                Button { player.runTask() } label: {
                    Label("识别歌词",systemImage:"sparkles").font(.callout.weight(.medium))
                        .padding(.horizontal,15).padding(.vertical,8)
                        .background(Color.white.opacity(0.12),in:Capsule())
                }.buttonStyle(.plain)
            } else { Text(player.options.mix.transition.label).font(.callout).foregroundColor(palette.accent) }
        }
    }

    private func metadata(centered:Bool) -> some View {
        VStack(alignment:centered ? .center : .leading,spacing:7) {
            Text(player.playing?.title ?? "").font(.system(size:focus ? 38 : 23,weight:.bold,design:.rounded))
                .minimumScaleFactor(0.62).lineLimit(1)
            let byline = [player.detail,player.playing?.album ?? ""].filter { !$0.isEmpty }
            if !byline.isEmpty {
                Text(byline.joined(separator:"  ·  ")).foregroundColor(.white.opacity(0.74))
                    .font(.system(size:focus ? 18 : 13,weight:.medium)).lineLimit(1)
            }
            let quality = player.quality.label(player.diagnostics)
            if !quality.isEmpty {
                Text(quality).font(.caption.monospacedDigit()).foregroundColor(palette.accent)
                    .lineLimit(1).minimumScaleFactor(0.75)
            }
        }.frame(maxWidth:.infinity,alignment:centered ? .center : .leading)
    }

    private var nextSong: some View {
        HStack(spacing:9) {
            if let next = player.upcoming, player.loopStart == nil {
                Button { player.toggleQueue() } label: {
                    HStack(spacing:8) {
                        Image(systemName:"forward.end.fill").foregroundColor(palette.accent)
                        Text("下一首").foregroundColor(.white.opacity(0.63))
                        Text(next.title).lineLimit(1)
                    }
                }.buttonStyle(.plain)
            } else {
                Text(player.options.musicOrder.rawValue).foregroundColor(.secondary)
            }
            Spacer(minLength:1)
            Text(player.loudness.isEmpty ? player.options.mix.transition.label : player.loudness)
                .lineLimit(1).foregroundColor(palette.accent)
        }.font(.caption).frame(height:18)
    }
}
