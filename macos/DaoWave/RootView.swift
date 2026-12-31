import SwiftUI
import AppKit

let mint = Color(red:0.32,green:0.94,blue:0.78)
let ink = Color(red:0.047,green:0.055,blue:0.07)
let panel = Color.white.opacity(0.045)

private struct VideoCanvas: NSViewRepresentable {
    let surface: NSView
    func makeNSView(context: Context) -> NSView { surface }
    func updateNSView(_ nsView: NSView, context: Context) {}
}

@MainActor
struct RootView: View {
    @ObservedObject var player: Player

    var body: some View {
        VStack(spacing:0) {
            HStack(spacing:0) {
                sidebar
                Divider()
                VStack(spacing:18) {
                    header
                    HStack(alignment:.top,spacing:18) {
                        if player.section == .ai { models }
                        else if player.section == .vault && !player.unlocked { passwordForm }
                        else if player.section == .music { MusicBrowser(player:player) }
                        else if player.section == .video { VideoBrowser(player:player) }
                        else { library }
                        stage
                    }
                    if !player.message.isEmpty {
                        HStack {
                            Image(systemName:"info.circle").foregroundColor(mint)
                            Text(player.message).lineLimit(3).textSelection(.enabled)
                            Spacer()
                            Button { player.message = "" } label: { Image(systemName:"xmark") }.buttonStyle(.plain)
                        }.padding(12).background(panel,in:RoundedRectangle(cornerRadius:10))
                    }
                }.padding(22)
            }
            Divider()
            Transport(timeline:player.timeline,player:player)
        }
        .frame(maxWidth:.infinity,maxHeight:.infinity)
        .background(ink).preferredColorScheme(.dark).accentColor(mint)
        .sheet(isPresented:$player.settingsPresented) { SettingsCenter(player:player) }
        .sheet(isPresented:$player.editorPresented) { CueEditor(player:player) }
    }

    private var sidebar: some View {
        VStack(alignment:.leading,spacing:8) {
            HStack(spacing:9) {
                Image(systemName:"waveform.circle.fill").font(.system(size:30)).foregroundColor(mint)
                Text("DaoWave").font(.system(size:20,weight:.bold,design:.rounded))
            }.padding(.bottom,32)
            Text("媒体空间").font(.caption).foregroundColor(.secondary).padding(.bottom,5)
            ForEach(SectionID.allCases,id:\.self) { section in
                let selected = section == player.section
                Button { player.select(section) } label: {
                    HStack(spacing:12) {
                        Image(systemName:section.icon).frame(width:20)
                        Text(section.rawValue).fontWeight(.medium)
                        Spacer()
                        if section == .ai && player.task.flag("running") {
                            ProgressView().controlSize(.small)
                        }
                    }.padding(12).foregroundColor(selected ? mint : Color.white.opacity(0.78))
                        .background(selected ? mint.opacity(0.11) : Color.clear,in:RoundedRectangle(cornerRadius:11))
                        .contentShape(Rectangle())
                }.buttonStyle(.plain)
            }
            Spacer()
            Button { player.showSettings(.history) } label: {
                Label("听歌统计",systemImage:"chart.bar.fill")
            }.buttonStyle(.plain).padding(.bottom,8)
            Button { player.showSettings() } label: {
                Label("系统设置",systemImage:"gearshape")
            }.buttonStyle(.plain).padding(.bottom,8).help("系统设置 ⌘,")
            Button { NSWorkspace.shared.open(player.data) } label: {
                Label("打开数据目录", systemImage:"folder")
            }.buttonStyle(.plain).foregroundColor(.secondary).padding(.bottom,6)
        }.padding(18).frame(width:186).background(Color.white.opacity(0.025))
    }

    private var header: some View {
        HStack(spacing:12) {
            Text(player.section.rawValue).font(.system(size:26,weight:.bold))
            Spacer()
            if player.section != .ai && (player.section != .vault || player.unlocked) {
                TextField(player.section == .music ? "搜索歌曲、歌手或专辑" : "搜索名称",text:$player.search).textFieldStyle(.roundedBorder).frame(maxWidth:200)
                Button { player.refresh(force:true) } label: { Image(systemName:"arrow.clockwise") }.help("刷新")
            }
            if player.section == .vault && player.unlocked {
                Menu("从视频库移入") {
                    ForEach(player.videos) { video in
                        Button(video.title) { player.transfer(video) }.disabled(video.row.flag("missing"))
                    }
                }.frame(width:135).disabled(player.busy || player.videos.isEmpty || player.task.flag("pending"))
                Button("锁定") { player.lock() }
            } else if player.section == .video || player.section == .music {
                Button { player.pick(musicOnly:player.section == .music) } label: {
                    Label(player.section == .video ? "移入视频" : "添加音乐",systemImage:"plus")
                }.buttonStyle(.borderedProminent).tint(mint).foregroundColor(ink).disabled(player.busy)
            }
        }
    }

    private var library: some View {
        ScrollView {
            LazyVStack(spacing:7) {
                ForEach(player.items) { item in
                    HStack {
                        Button { player.play(item) } label: {
                            HStack(spacing:12) {
                                Image(systemName:player.playing?.id == item.id ? "waveform" : player.section.icon)
                                    .foregroundColor(mint).frame(width:40,height:42)
                                    .background(mint.opacity(0.08),in:RoundedRectangle(cornerRadius:9))
                                VStack(alignment:.leading,spacing:5) {
                                    Text(item.title).fontWeight(.medium).lineLimit(2)
                                    Text(item.summary).font(.caption).foregroundColor(.secondary)
                                }
                                Spacer(minLength:0)
                            }.contentShape(Rectangle())
                        }.buttonStyle(.plain).disabled(player.busy || item.row.flag("missing"))
                        if item.kind == "vault" {
                            Button { player.transfer(item) } label: { Image(systemName:"lock.open") }
                                .help("移回普通库").disabled(player.busy)
                        }
                    }.padding(10).background(player.playing?.id == item.id ? mint.opacity(0.11) : panel,
                                            in:RoundedRectangle(cornerRadius:12))
                }
            }
            if player.items.isEmpty {
                Text(emptyTitle).foregroundColor(.secondary).padding(.top,48)
            }
        }.frame(minWidth:240,idealWidth:310,maxWidth:360,maxHeight:.infinity)
    }

    private var emptyTitle: String {
        if !player.search.isEmpty { return "没有匹配的媒体" }
        if player.section == .vault { return "从视频库选择已入库的影片" }
        return player.section == .video ? "点击「移入视频」开始" : "点击「添加音乐」开始"
    }

    private var stage: some View {
        VStack(alignment:.leading,spacing:14) {
            ZStack {
                Color.black
                VideoCanvas(surface:player.dock)
                    .frame(maxWidth:.infinity,maxHeight:.infinity)
                if player.playing == nil || player.playing?.kind == "music" {
                    RadialGradient(colors:[mint.opacity(0.18),ink],center:.center,startRadius:4,endRadius:320)
                    VStack(spacing:18) {
                        if player.busy { ProgressView() }
                        else if player.playing?.kind == "music" {
                            AlbumArt(image:player.cover,size:160).shadow(color:.black.opacity(0.4),radius:16,y:6)
                            Text(player.playing?.title ?? "").font(.title2.bold()).lineLimit(1)
                        } else {
                            Image(systemName:player.section.icon)
                                .font(.system(size:48,weight:.light)).foregroundColor(mint)
                            Text(player.playing?.title ?? "DaoWave").font(.title2.bold()).lineLimit(2)
                        }
                    }.padding(24)
                }
                if player.picture {
                    Button("返回主窗口") { player.floating?.closePicture() }
                }
                if player.options.showCaptions && !player.line.isEmpty && !player.picture {
                    VStack {
                        Spacer()
                        Text(player.line).font(.system(size:CGFloat(player.options.captionSize),weight:.medium)).multilineTextAlignment(.center)
                            .lineLimit(5).minimumScaleFactor(0.65)
                            .foregroundColor(.white).padding(9)
                            .background(Color.black.opacity(player.options.captionOpacity),in:RoundedRectangle(cornerRadius:9))
                    }.padding(.horizontal,20).padding(.bottom,CGFloat(player.options.captionBottom)).allowsHitTesting(false)
                }
            }.clipShape(RoundedRectangle(cornerRadius:16))
            HStack {
                VStack(alignment:.leading,spacing:5) {
                    Text(player.playing?.title ?? "尚未播放").font(.headline).lineLimit(1)
                    Text(player.detail).font(.caption).foregroundColor(.secondary).lineLimit(1)
                }
                Spacer()
                if player.playing?.kind == "music" {
                    LyricsButton(player:player)
                    Button { player.floating?.showMini() } label: { Image(systemName:"pip.enter") }
                        .help("迷你播放器")
                }
                if player.playing?.kind == "video" {
                    Button { player.floating?.togglePicture() } label: {
                        Image(systemName:player.picture ? "pip.exit" : "pip.enter")
                    }.help("切换画中画 ⌘P")
                }
                if let item = player.playing, item.isPublic {
                    Button { player.floating?.closePicture(); player.editorPresented = true } label: {
                        Image(systemName:"square.and.pencil")
                    }.help("编辑字幕或歌词")
                    Button(item.kind == "music" ? "识别歌词" : "生成字幕") { player.runTask() }

                }
            }
        }.frame(minWidth:360,maxWidth:.infinity,maxHeight:.infinity)
    }

    private var passwordForm: some View {
        VStack(alignment:.leading,spacing:14) {
            Image(systemName:"lock.shield.fill").font(.largeTitle).foregroundColor(mint)
            Text(player.exists == false ? "设置隐私库密码" : "解锁隐私库").font(.title3.bold())
            if player.exists != nil {
                SecureField("至少 10 个字符",text:$player.password).textFieldStyle(.roundedBorder)
                if player.exists == false {
                    SecureField("再次输入密码",text:$player.confirmation).textFieldStyle(.roundedBorder)
                    Text("忘记密码将无法恢复，请妥善保管。").foregroundColor(.secondary)
                }
                Button(player.exists == false ? "创建" : "解锁") { player.unlock() }
                    .keyboardShortcut(.defaultAction).disabled(player.busy || player.password.count < 10)
            }
            Text("切换应用或离开隐私库时自动锁定。").font(.caption).foregroundColor(.secondary)
        }.padding(22).frame(width:300).background(panel,in:RoundedRectangle(cornerRadius:16))
    }

    private var models: some View {
        ScrollView {
        VStack(alignment:.leading,spacing:18) {
            Text("本机模型").font(.headline)
            if !player.task.flag("engine") {
                Button("安装配套引擎…") { player.installEngine() }
            } else {
                model("whisper","Whisper · 多语言识别")
                model("gemma","Gemma 3 · 中文翻译")
            }
            Divider()
            Text("安装模型需要联网。识别和翻译在本机完成，隐私库内禁用 AI。")
                .font(.callout).foregroundColor(.secondary).fixedSize(horizontal:false,vertical:true)
            TaskList(player:player)
        }.padding(16).frame(maxWidth:.infinity).background(panel,in:RoundedRectangle(cornerRadius:16))
        }.frame(width:315)
    }

    private func model(_ key:String, _ name:String) -> some View {
        HStack {
            Text(name)
            Spacer()
            Button(player.task.flag(key) ? "重新安装" : "安装") { player.runTask(key) }

        }
    }
}

@MainActor
private struct Transport: View {
    @ObservedObject var timeline: Timeline
    @ObservedObject var player: Player
    var body: some View {
        HStack(spacing:13) {
            Button { player.advance(-1) } label: { Image(systemName:"backward.end.fill") }
            Button { player.skip(-1) } label: { Image(systemName:"gobackward") }.help("后退")
            Button { player.control("pause",!player.paused) } label: {
                Image(systemName:player.paused ? "play.fill" : "pause.fill")
                    .foregroundColor(ink).frame(width:42,height:42).background(mint,in:Circle())
            }.keyboardShortcut(.space,modifiers:[])
            Button { player.skip(1) } label: { Image(systemName:"goforward") }.help("前进")
            Button { player.advance(1) } label: { Image(systemName:"forward.end.fill") }
            Text(clockText(timeline.position)).monospacedDigit()
            Slider(value:$timeline.position,in:0...max(1,player.duration)) { editing in
                timeline.scrubbing = editing
                if !editing { player.control("seek",timeline.position) }
            }
            Text(clockText(player.duration)).monospacedDigit().foregroundColor(.secondary)
            Divider().frame(height:18)
            RateMenu(player:player)
            PlaybackTools(player:player)
            Button { player.mute() } label: {
                Image(systemName:player.volume == 0 ? "speaker.slash.fill" : "speaker.wave.2.fill")
            }.frame(width:22).help("静音或恢复")
            Slider(value:$player.volume,in:0...1) { editing in
                if !editing { player.setVolume(player.volume) }
            }.frame(width:76)
            Button { player.stopPlayback() } label: { Image(systemName:"stop.fill") }.help("停止并保存播放位置")
            Button { NSApp.keyWindow?.toggleFullScreen(nil) } label: {
                Image(systemName:"arrow.up.left.and.arrow.down.right")
            }.help("切换全屏")
        }.buttonStyle(.plain).font(.system(size:14,weight:.medium)).padding(.horizontal,28)
            .frame(height:82).background(panel).disabled(player.playing == nil)
    }
}
