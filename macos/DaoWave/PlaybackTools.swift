import SwiftUI
import Combine

@MainActor
struct RateMenu: View {
    @ObservedObject var player: Player
    var body: some View {
        Menu {
            ForEach(PlaybackOptions.rates,id:\.self) { rate in
                Button(String(format:"%g×",rate)) { player.control("speed",rate) }
            }
        } label: {
            Text(String(format:"%g×",player.speed)).monospacedDigit()
        }.frame(width:70).help("本次播放倍速")
    }
}

@MainActor
struct PlaybackTools: View {
    @ObservedObject var player: Player
    @State private var open = false
    var body: some View {
        Button { open.toggle() } label: {
            Image(systemName:"slider.horizontal.3").foregroundColor(player.loopStart == nil ? .white : mint)
        }.help("区间循环、音轨、章节和播放信息")
        .popover(isPresented:$open,arrowEdge:.top) {
            PlaybackInspector(player:player).preferredColorScheme(.dark)
        }
        .onChange(of:player.playing?.id) { _ in open = false }
    }
}

@MainActor
private struct PlaybackInspector: View {
    @ObservedObject var player: Player
    @State private var page = "控制"
    private var stats: Object { player.diagnostics }
    private let timer = Timer.publish(every:1,on:.main,in:.common).autoconnect()
    private var pages: [String] {
        var values = ["控制","信息"]
        if player.hardwareSurface { values.append("画面") }
        if !player.chapters.isEmpty { values.append("章节") }
        return values
    }

    var body: some View {
        VStack(alignment:.leading,spacing:16) {
            Picker("播放工具",selection:$page) {
                ForEach(pages,id:\.self) { Text($0) }
            }.labelsHidden().pickerStyle(.segmented)
            switch page {
            case "信息": information
            case "画面": picture
            case "章节": chapters
            default: controls
            }
        }.padding(18).frame(width:362).accentColor(mint)
        .onAppear { player.readDiagnostics() }
        .onReceive(timer) { _ in if page == "信息" { player.readDiagnostics() } }
        .onChange(of:page) { if $0 == "信息" { player.readDiagnostics() } }
    }

    private var controls: some View {
        VStack(alignment:.leading,spacing:14) {
            if !player.tracks.isEmpty {
                Picker("音轨",selection:Binding(get:{player.currentTrack},set:{player.selectTrack($0)})) {
                    ForEach(player.tracks.indices,id:\.self) { i in Text(player.tracks[i].string("label")).tag(i) }
                }
            }
            if player.playing?.kind == "music" {
                Picker("播放顺序",selection:$player.options.musicOrder) {
                    ForEach(MusicOrder.allCases,id:\.self) { Text($0.rawValue) }
                }
            }
            Toggle("显示字幕或歌词",isOn:$player.options.showCaptions)
            HStack {
                Text(player.playing?.kind == "music" ? "本曲歌词延迟" : "字幕延迟")
                Spacer()
                Text(String(format:"%+.1f 秒",player.captionDelay)).monospacedDigit()
                Stepper("字幕延迟",value:Binding(get:{ player.captionDelay },set:player.adjustCaptionDelay),in:-10...10,step:0.1).labelsHidden()
                Button("归零") { player.adjustCaptionDelay(0) }
            }
            Divider()
            HStack {
                Text("A–B 区间循环").font(.headline)
                Spacer()
                Text("⌘B").foregroundColor(.secondary)
            }
            HStack {
                Text(player.loopStart.map(clockText) ?? "--:--")
                Image(systemName:"arrow.right").foregroundColor(.secondary)
                Text(player.loopEnd.map(clockText) ?? "--:--")
                Spacer()
                if player.loopEnd == nil {
                    Button(player.loopStart == nil ? "设起点 A" : "设终点 B") { player.markLoop() }
                }
                if player.loopStart != nil { Button("清除") { player.clearLoop() } }
            }.monospacedDigit()
            if let deadline = player.sleepDeadline {
                Text("停止播放时间 " + deadline.formatted(date:.omitted,time:.shortened)).foregroundColor(mint)
            }
        }
    }

    private func field(_ title:String, _ value:String) -> some View {
        HStack(alignment:.firstTextBaseline) {
            Text(title).foregroundColor(.secondary)
            Spacer()
            Text(value.isEmpty ? "—" : value).monospacedDigit().lineLimit(2)
        }
    }

    private func metric(_ key:String, _ format:String, divisor:Double = 1) -> String {
        let n = stats.number(key)
        return n > 0 ? String(format:format,n/divisor) : "—"
    }

    private var information: some View {
        VStack(alignment:.leading,spacing:9) {
            if player.playing?.kind != "music" {
                field("显示路径",player.displayPath)
                field("源色彩",[stats.string("primaries"),stats.string("transfer"),stats.string("pixelFormat")].joined(separator:" "))
                field("音画偏差",String(format:"%.1f ms",stats.number("sync")))
                if player.protectingPlayback { field("AI 调度","掉帧保护中") }
                field("视频编码",stats.string("codec").uppercased())
                field("分辨率",metric("width","%.0f") + " × " + metric("height","%.0f"))
                field("视频码率",metric("videoRate","%.2f Mbps",divisor:1e6))
                field("源帧率",metric("fps","%.2f fps"))
                field("滤镜输出估算",metric("filterFps","%.2f fps"))
                field("硬件解码",stats.string("decoder") == "no" ? "未启用" : stats.string("decoder"))
                field("累计掉帧",String(Int(stats.number("dropped"))))
                Divider()
            }
            field("音频编码",stats.string("audio").uppercased())
            if player.playing?.kind == "music" {
                let info = player.quality
                field("音频码率",stats.number("audioRate") <= 0 && info.bitrate > 0
                      ? String(format:"≈%.0f kbps",info.bitrate/1000) : metric("audioRate","%.0f kbps",divisor:1000))
                field("源音频位深",info.bits > 0 ? "\(info.bits) bit" : "—")
                field("源采样率",info.rate > 0 ? String(format:"%g kHz",info.rate/1000) : metric("sampleRate","%g kHz",divisor:1000))
            } else {
                field("音频码率",metric("audioRate","%.0f kbps",divisor:1000))
                field("采样率",metric("sampleRate","%g kHz",divisor:1000))
            }
            field("播放器输出采样率",metric("outputSampleRate","%g kHz",divisor:1000))
            field("声道",stats.string("channels"))
            field("音频输出",stats.string("output"))
            Text("每秒更新 · — 表示当前解码器未提供数据").font(.caption).foregroundColor(.secondary)
        }
    }

    private func slider(_ name:String,_ value:Binding<Double>,_ range:ClosedRange<Double>) -> some View {
        HStack {
            Text(name).frame(width:48,alignment:.leading)
            Slider(value:value,in:range,step:1) { moving in if !moving { player.applyPicture() } }
            Text("\(Int(value.wrappedValue))").monospacedDigit().frame(width:35)
        }
    }

    private var picture: some View {
        VStack(alignment:.leading,spacing:12) {
            slider("亮度",$player.adjustments.brightness,40...180)
            slider("对比度",$player.adjustments.contrast,40...180)
            slider("饱和度",$player.adjustments.saturation,0...200)
            slider("锐度",$player.adjustments.sharpness,0...100)
            Button("恢复默认画面") { player.adjustments = VideoAdjustments(); player.applyPicture() }
            Text("调节仅对本次播放生效。").font(.caption).foregroundColor(.secondary)
        }
    }

    private var chapters: some View {
        ScrollView {
            LazyVStack(spacing:6) {
                ForEach(player.chapters.indices,id:\.self) { i in
                    let row = player.chapters[i]
                    Button { player.control("seek",row.number("start")) } label: {
                        HStack {
                            Text(clockText(row.number("start"))).monospacedDigit().foregroundColor(mint)
                            Text(row.string("title").isEmpty ? "章节 \(i+1)" : row.string("title")).lineLimit(1)
                            Spacer()
                        }.padding(8).contentShape(Rectangle())
                    }.buttonStyle(.plain)
                }
            }
        }.frame(height:255)
    }
}
