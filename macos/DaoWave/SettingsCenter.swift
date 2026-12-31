import SwiftUI
import AppKit

enum SettingsPage: String, CaseIterable {
    case playback = "播放", desktop = "系统集成", audio = "音频与均衡器", captions = "字幕与歌词", history = "听歌统计", storage = "存储空间", data = "数据管理"
    var icon: String {
        switch self {
        case .playback: return "play.circle"
        case .desktop: return "menubar.rectangle"
        case .audio: return "slider.vertical.3"
        case .captions: return "captions.bubble"
        case .history: return "chart.bar"
        case .storage: return "externaldrive"
        case .data: return "archivebox"
        }
    }
}

@MainActor
struct SettingsCenter: View {
    @ObservedObject var player: Player
    @State private var moving = false

    var body: some View {
        HStack(spacing:0) {
            VStack(alignment:.leading,spacing:6) {
                Text("系统设置").font(.title2.bold()).padding(.bottom,20)
                ForEach(SettingsPage.allCases,id:\.self) { tab in
                    let selected = player.settingsPage == tab
                    Button { player.settingsPage = tab } label: {
                        HStack {
                            Image(systemName:tab.icon).frame(width:20)
                            Text(tab.rawValue)
                            Spacer()
                        }.padding(11).foregroundColor(selected ? mint : Color.white.opacity(0.8))
                            .background(selected ? mint.opacity(0.1) : .clear,in:RoundedRectangle(cornerRadius:10))
                            .contentShape(Rectangle())
                    }.buttonStyle(.plain)
                }
                Spacer()
                Text("DaoWave   ·   macOS").font(.caption).foregroundColor(.secondary)
            }.padding(18).frame(width:178).background(panel).disabled(moving)
            Divider()
            VStack(alignment:.leading,spacing:18) {
                HStack {
                    Text(player.settingsPage.rawValue).font(.title2.weight(.semibold))
                    Spacer()
                    Button("完成") { player.settingsPresented = false }
                        .keyboardShortcut(.cancelAction).disabled(moving)
                }
                ScrollView {
                    VStack(alignment:.leading,spacing:16) {
                        switch player.settingsPage {
                        case .playback: playback
                        case .desktop: DesktopSettings(desktop:player.desktop)
                        case .audio: EqualizerSettings(player:player)
                        case .captions: captions
                        case .history: ListeningDashboard(player:player)
                        case .storage: StorageSettings(player:player,moving:$moving)
                        case .data: DataCenter(player:player,moving:$moving)
                        }
                    }.frame(maxWidth:.infinity,alignment:.topLeading).padding(.trailing,8)
                }
                if !player.message.isEmpty && player.settingsPage == .audio {
                    Text(player.message).font(.caption).foregroundColor(.secondary).lineLimit(2)
                }
            }.padding(22)
        }.frame(width:790,height:514).background(ink).accentColor(mint).preferredColorScheme(.dark)
            .interactiveDismissDisabled(moving)
    }

    private var playback: some View {
        VStack(alignment:.leading,spacing:18) {
            Picker("视频输出",selection:$player.options.display) {
                ForEach(PlaybackOptions.Display.allCases,id:\.self) { Text($0.rawValue) }
            }
            Text("Metal 为实验选项，下次打开普通视频生效。自动 HDR 需支持 EDR 的屏幕，系统画中画模式使用 SDR。")
                .font(.caption).foregroundColor(.secondary)
            Picker("视频连播",selection:$player.options.videoOrder) {
                ForEach(VideoOrder.allCases,id:\.self) { Text($0.rawValue) }
            }
            Picker("打开视频时的倍速",selection:$player.options.videoSpeed) {
                ForEach(PlaybackOptions.rates,id:\.self) { Text(String(format:"%g×",$0)) }
            }
            Picker("音乐播放顺序",selection:$player.options.musicOrder) {
                ForEach(MusicOrder.allCases,id:\.self) { Text($0.rawValue) }
            }
            Picker("前进与后退",selection:$player.options.seekSeconds) {
                ForEach([5,10,15,30],id:\.self) { Text("\($0) 秒") }
            }
            Divider()
            Toggle("允许控制中心与耳机按键控制播放",isOn:$player.options.systemControls)
            Text("系统可在锁屏时显示普通媒体的标题和封面。进入隐私库后会清除系统播放信息。")
                .font(.caption).foregroundColor(.secondary).fixedSize(horizontal:false,vertical:true)
            HStack {
                Label("睡眠定时",systemImage:"moon")
                Spacer()
                if let deadline = player.sleepDeadline {
                    Text(deadline.formatted(date:.omitted,time:.shortened) + " 停止").foregroundColor(mint)
                }
                Menu(player.sleepDeadline == nil ? "未开启" : "更改时间") {
                    Button("关闭") { player.setSleep(0) }
                    ForEach([1,10,15,30,45,60,90,120],id:\.self) { n in
                        Button("\(n) 分钟") { player.setSleep(n) }
                    }
                }.frame(width:114)
            }
            Text("定时到达后停止播放，编辑中的草稿会保留，后台任务继续。").font(.caption).foregroundColor(.secondary)
            Divider()
            Text("⌘B  标记区间或结束循环     ⌘U  静音     ⌘P  画中画     ⌘1  返回主窗口")
                .font(.caption).foregroundColor(.secondary)
        }
    }

    private var captions: some View {
        VStack(alignment:.leading,spacing:17) {
            ZStack(alignment:.bottom) {
                LinearGradient(colors:[Color(red:0.10,green:0.24,blue:0.26),Color(red:0.04,green:0.08,blue:0.14)],
                               startPoint:.topLeading,endPoint:.bottomTrailing)
                Text("Water flows on.\n水流不息。").multilineTextAlignment(.center)
                    .font(.system(size:CGFloat(player.options.captionSize),weight:.medium))
                    .padding(8).background(Color.black.opacity(player.options.captionOpacity),in:RoundedRectangle(cornerRadius:8))
                    .padding(.bottom,CGFloat(player.options.captionBottom))
            }.frame(height:210).clipShape(RoundedRectangle(cornerRadius:14))
            Toggle("在播放器和画中画中显示字幕或歌词",isOn:$player.options.showCaptions)
            adjustment("主画面字号",$player.options.captionSize,13...36,unit:" pt")
            adjustment("底部安全距离",$player.options.captionBottom,8...100,unit:" pt")
            adjustment("字幕底色",$player.options.captionOpacity,0...1,unit:"%",scale:100)
            Button("恢复默认样式") {
                let defaults = PlaybackOptions()
                player.options.captionSize = defaults.captionSize
                player.options.captionBottom = defaults.captionBottom
                player.options.captionOpacity = defaults.captionOpacity
            }
        }
    }

    private func adjustment(_ name:String,_ value:Binding<Double>,_ range:ClosedRange<Double>,
                            unit:String,scale:Double = 1) -> some View {
        HStack {
            Text(name).frame(width:92,alignment:.leading)
            Slider(value:value,in:range,step:1/scale)
            Text("\(Int((value.wrappedValue*scale).rounded()))\(unit)").monospacedDigit().frame(width:60)
        }
    }
}

@MainActor
private struct EqualizerSettings: View {
    @ObservedObject var player: Player
    @State private var draft = Equalizer()

    var body: some View {
        VStack(alignment:.leading,spacing:14) {
            OutputSettings(player:player)
            Divider()
            mixSettings
            Divider()
            if let song = player.playing, song.kind == "music" {
                Toggle("仅为本曲保存均衡器",isOn:Binding(get:{ player.songTone },set:{ on in
                    if !on { draft = player.options.equalizer }
                    player.applyEqualizer(draft,individual:on)
                }))
                Text(player.songTone ? "独立音效 · " + song.title : "正在调整全局音效，已有独立设置的歌曲不受影响。")
                    .lineLimit(1).font(.caption).foregroundColor(.secondary)
            }
            HStack {
                Toggle("音乐十段均衡器",isOn:Binding(get:{ draft.enabled },set:{ on in
                    draft.enabled = on
                    player.applyEqualizer(draft)
                }))
                Spacer()
                Menu(draft.name) {
                    ForEach(Equalizer.presets.indices,id:\.self) { i in
                        Button(Equalizer.presets[i].name) {
                            draft.bands = Equalizer.presets[i].bands
                            draft.enabled = true
                            player.applyEqualizer(draft)
                        }
                    }
                }.frame(width:100)
                Button("重置") { draft = Equalizer(); player.applyEqualizer(draft) }
            }
            HStack(spacing:0) {
                ForEach(Equalizer.frequencies.indices,id:\.self) { i in band(i) }
            }.padding(12).background(panel,in:RoundedRectangle(cornerRadius:14)).disabled(!draft.enabled)
            HStack {
                Text("前置增益")
                Slider(value:$draft.gain,in:-12...6,step:1) { moving in if !moving { player.applyEqualizer(draft) } }
                Text(String(format:"%+.0f dB",draft.gain)).monospacedDigit().frame(width:58)
            }.disabled(!draft.enabled)
            Text("频率单位 Hz，增益范围 ±12 dB。抬高频段时会自动预留余量。仅影响音乐播放，原文件保持不变。")
                .font(.caption).foregroundColor(.secondary).fixedSize(horizontal:false,vertical:true)
        }.onAppear { loadTone() }
            .onChange(of:player.playing?.id) { _ in loadTone() }
            .onChange(of:player.songTone) { _ in loadTone() }
    }

    private func loadTone() {
        if let song = player.playing, song.kind == "music" { draft = player.tone(song) }
        else { draft = player.options.equalizer }
    }

    private var mixSettings: some View {
        VStack(alignment:.leading,spacing:12) {
            Label("歌曲衔接",systemImage:"waveform.path").font(.headline)
            Picker("歌曲衔接",selection:$player.options.mix.transition) {
                ForEach(SongTransition.allCases,id:\.self) { Text($0.label).tag($0) }
            }.pickerStyle(.segmented).labelsHidden()
            if player.options.mix.transition == .fade {
                Stepper("淡化时长  \(player.options.mix.seconds) 秒",value:$player.options.mix.seconds,in:1...8)
                Text("曲尾与下一首逐渐交叠，短曲会缩短淡化时长。")
                    .font(.caption).foregroundColor(.secondary)
            } else {
                Text(player.options.mix.transition == .gapless
                     ? "预载下一首，适合连续录音、现场专辑。保留录音中的静音。"
                     : "一首播放结束后再打开下一首。").font(.caption).foregroundColor(.secondary)
            }
            Divider()
            Picker("自动响度均衡",selection:$player.options.mix.normalization) {
                ForEach(LoudnessMode.allCases,id:\.self) { Text($0.label).tag($0) }
            }
            if !player.loudness.isEmpty {
                Label(player.loudness,systemImage:"speaker.wave.2").font(.caption).foregroundColor(mint)
            }
            Text("后台分析并缓存每首歌的增益。快速模式估算平均音量，全曲模式测量综合响度并保留峰值余量。")
                .font(.caption).foregroundColor(.secondary).fixedSize(horizontal:false,vertical:true)
        }.padding(16).background(mint.opacity(0.055),in:RoundedRectangle(cornerRadius:14))
    }

    private func band(_ i:Int) -> some View {
        VStack(spacing:9) {
            Text(String(format:"%+.0f",draft.bands[i])).font(.caption.monospacedDigit()).foregroundColor(mint)
            Slider(value:$draft.bands[i],in:-12...12,step:1) { moving in
                if !moving { player.applyEqualizer(draft) }
            }.frame(width:136).rotationEffect(.degrees(-90)).frame(width:36,height:136)
                .accessibilityLabel(Text(Equalizer.frequencies[i] + " Hz"))
            Text(Equalizer.frequencies[i]).font(.caption.monospacedDigit()).foregroundColor(.secondary)
        }.frame(maxWidth:.infinity)
    }
}

@MainActor
private struct StorageSettings: View {
    @ObservedObject var player: Player
    @Binding var moving: Bool
    @State private var vault = Object()
    @State private var notice = ""

    var body: some View {
        VStack(alignment:.leading,spacing:16) {
            Label("普通视频库",systemImage:"film").font(.headline)
            Text(player.rootPath).textSelection(.enabled).foregroundColor(.secondary)
            Text("共 \(player.videos.count) 部 · \(size(player.videos))    回收站 \(size(player.trash))")
            HStack {
                Button("打开视频库") { NSWorkspace.shared.open(URL(fileURLWithPath:player.rootPath)) }
                Button("打开应用数据目录") { NSWorkspace.shared.open(player.data) }
            }
            Text("在视频库顶部的文件夹菜单中可更改新视频保存位置和回收站保留时间。")
                .font(.caption).foregroundColor(.secondary)
            Divider()
            Label("隐私库",systemImage:"lock.shield").font(.headline)
            if !vault.isEmpty {
                Text(vault.string("path")).textSelection(.enabled).foregroundColor(.secondary)
                if !vault.flag("exists") { Text("请先在隐私库中设置密码。") }
                else { vaultActions }
            }
            if moving { ProgressView("正在验证并更新存储位置，请勿拔出硬盘…") }
            if !notice.isEmpty { Text(notice).foregroundColor(.orange).fixedSize(horizontal:false,vertical:true) }
        }.onAppear { load() }
    }

    private var vaultActions: some View {
        VStack(alignment:.leading,spacing:12) {
            if vault.flag("online") {
                Text("已连接 · " + ByteCountFormatter.string(fromByteCount:Int64(vault.number("bytes")),countStyle:.file))
                HStack {
                    Button("迁移到其他目录…") { move(reset:false,reconnect:false) }
                    if vault.flag("custom") { Button("迁回默认位置…") { move(reset:true,reconnect:false) } }
                }
            } else {
                Text("外接硬盘离线，接入后可重新定位原加密目录。")
                HStack {
                    Button("重新定位…") { move(reset:false,reconnect:true) }
                    Button("刷新连接") { load() }
                }
            }
            Text("移动前请停止播放并完成或取消队列任务。迁移将一并复制和验证加密文件，切换成功后清理原目录。")
                .font(.caption).foregroundColor(.secondary).fixedSize(horizontal:false,vertical:true)
        }.disabled(moving)
    }

    private func size(_ items:[Media]) -> String {
        ByteCountFormatter.string(fromByteCount:items.reduce(Int64(0)) { $0 + Int64($1.row.number("bytes")) },countStyle:.file)
    }

    private func load() {
        Bridge.send(["op":"storage"]) { reply in
            vault = reply["value"] as? Object ?? [:]
            if let error = reply["error"] as? String { notice = error }
        }
    }

    private func move(reset:Bool,reconnect:Bool) {
        guard !moving, player.playing == nil, !player.busy, !player.task.flag("pending") else {
            notice = "请先停止播放并完成或取消队列任务。"; return
        }
        var request: Object = ["op":reconnect ? "reconnectVault":"moveVault","reset":reset]
        if !reset {
            let panel = NSOpenPanel()
            panel.canChooseFiles = false
            panel.canChooseDirectories = true
            panel.message = reconnect ? "选择原隐私库目录" : "选择新位置，隐私库将放入 DaoWave Private 子目录。"
            guard panel.runModal() == .OK, let path = panel.url?.path else { return }
            request["path"] = path
        }
        let prompt = NSAlert()
        prompt.messageText = reconnect ? "验证密码并连接原隐私库" : "验证密码并迁移整个隐私库"
        prompt.informativeText = reset ? "迁回默认位置" : request.string("path")
        let password = NSSecureTextField(frame:NSRect(x:0,y:0,width:280,height:24))
        password.placeholderString = "隐私库密码"
        prompt.accessoryView = password
        prompt.window.initialFirstResponder = password
        prompt.addButton(withTitle:"确认")
        prompt.addButton(withTitle:"取消")
        defer { password.stringValue = "" }
        guard prompt.runModal() == .alertFirstButtonReturn else { return }
        request["password"] = password.stringValue
        moving = true
        notice = ""
        Bridge.send(request) { reply in
            moving = false
            if let error = reply["error"] as? String { notice = error }
            else {
                let result = reply["value"] as? Object
                notice = result?.flag("removed") == true ? "隐私库位置已更新。" : "新位置已启用，旧目录未完全清理。"
                if player.section == .vault { player.lock() }
            }
            load()
        }
    }
}
