import SwiftUI
import AppKit

let mint = Color(red:0.39,green:0.93,blue:0.79)
let ink = Color(red:0.036,green:0.043,blue:0.062)
let panel = Color.white.opacity(0.045)

private struct VideoCanvas: NSViewRepresentable {
    let surface: NSView
    func makeNSView(context: Context) -> NSView { surface }
    func updateNSView(_ nsView: NSView, context: Context) {}
}

@MainActor
struct RootView: View {
    @ObservedObject var player: Player
    @FocusState private var passwordFocused: Bool
    private var compact: Bool { player.libraryLayout == .compact }
    private var fullscreen: Bool { player.immersive || player.musicFocus }

    var body: some View {
        VStack(spacing:0) {
            HStack(spacing:0) {
                if !fullscreen { sidebar; Divider() }
                VStack(spacing:compact ? 10 : 18) {
                    if !fullscreen && !compact { header }
                    HStack(alignment:.top,spacing:0) {
                        sidePane
                        stage
                    }
                    if !player.immersive && !player.message.isEmpty {
                        HStack {
                            Image(systemName:"info.circle").foregroundColor(mint)
                            Text(player.message).lineLimit(3).textSelection(.enabled)
                            Spacer()
                            Button { player.message = "" } label: { Image(systemName:"xmark") }.buttonStyle(DaoButtonStyle(.tool)).help("关闭提示")
                        }.padding(12).background(panel,in:RoundedRectangle(cornerRadius:10))
                    }
                }.padding(fullscreen ? 0 : (compact ? 12 : 22))
            }
            if !player.immersive {
                Divider()
                Transport(timeline:player.timeline,player:player)
            }
        }
        .frame(maxWidth:.infinity,maxHeight:.infinity)
        .background(LinearGradient(colors:[Color(red:0.055,green:0.087,blue:0.107),ink,ink],
                                   startPoint:.topLeading,endPoint:.bottomTrailing))
        .overlay(alignment:.bottom) {
            if player.immersive {
                Transport(timeline:player.timeline,player:player)
                    .background(Color.black.opacity(0.9))
                    .onHover { player.revealControls(keep:$0) }
                    .opacity(player.controlsVisible ? 1 : 0)
                    .animation(.easeInOut(duration:0.18),value:player.controlsVisible)
            }
        }
        .preferredColorScheme(.dark).accentColor(mint)
        .sheet(isPresented:$player.settingsPresented) { SettingsCenter(player:player) }
        .sheet(isPresented:$player.editorPresented) { CueEditor(player:player) }
        .sheet(item:Binding<CameraRecorder?>(get:{ player.camera },set:{ if $0 == nil { player.camera?.finishAndClose() } })) { camera in
            CameraSheet(recorder:camera)
        }
    }

    @ViewBuilder
    private var sidePane: some View {
        let queue = player.queueShown && player.playing?.kind == "music"
        let transcript = player.showTranscript && player.playing?.isPublic == true
        if !fullscreen {
            // Keep the browser's identity (playlist, filters and scroll position)
            // while giving the native video surface the entire available width.
            let visible = !compact && !queue && !transcript
            browser
                .frame(width:visible ? nil : 0).clipped()
                .opacity(visible ? 1 : 0).disabled(!visible)
                .allowsHitTesting(visible).accessibilityHidden(!visible)
                .padding(.trailing,visible ? 18 : 0)
        }
        if !player.immersive && queue {
            PlayingQueue(player:player).padding(.trailing,18)
        } else if !fullscreen && transcript {
            TranscriptPane(player:player).padding(.trailing,18)
        }
    }

    @ViewBuilder
    private var browser: some View {
        if player.section == .ai { models }
        else if player.section == .vault && !player.unlocked { passwordForm }
        else if player.section == .music { MusicBrowser(player:player) }
        else if player.section == .video { VideoBrowser(player:player).id(player.lastRecording) }
        else { library }
    }

    private var sidebar: some View {
        VStack(alignment:.leading,spacing:8) {
            HStack(spacing:9) {
                Image(nsImage:NSApp.applicationIconImage).resizable().interpolation(.high)
                    .frame(width:36,height:36).accessibilityHidden(true)
                if !compact { Text("DaoWave").font(.system(size:20,weight:.bold,design:.rounded)) }
            }.frame(maxWidth:.infinity,alignment:compact ? .center : .leading).padding(.bottom,compact ? 8 : 16)
            HStack(spacing:0) {
                if !compact {
                    Text("媒体空间").tracking(2).font(.caption).foregroundColor(.secondary)
                    Spacer(minLength:0)
                }
                if player.canToggleLibrary || compact {
                    let title = (compact ? "展开" : "收起") + player.section.rawValue
                    Button { player.toggleLibrary() } label: {
                        Image(systemName:"sidebar.left").font(.system(size:16,weight:.medium))
                            .frame(width:compact ? 44 : 30,height:compact ? 38 : 26)
                            .contentShape(Rectangle())
                    }.buttonStyle(DaoButtonStyle(.row)).keyboardShortcut("s",modifiers:[.command,.option])
                        .disabled(player.busy).accessibilityLabel(Text(title)).help(title + " ⌥⌘S")
                }
            }.padding(.bottom,5)
            ForEach(SectionID.allCases,id:\.self) { section in
                let selected = section == player.section
                Button { player.select(section) } label: {
                    HStack(spacing:12) {
                        Image(systemName:section.icon).frame(width:20)
                        if !compact {
                            Text(section.rawValue).fontWeight(.medium)
                            Spacer()
                            if section == .ai && player.task.flag("running") {
                                ProgressView().controlSize(.small)
                            }
                            if selected { Circle().fill(mint).frame(width:5,height:5) }
                        }
                    }.padding(12).foregroundColor(selected ? mint : Color.white.opacity(0.76))
                        .contentShape(Rectangle())
                        .overlay(alignment:.topTrailing) {
                            if compact && section == .ai && player.task.flag("running") {
                                Circle().fill(mint).frame(width:6,height:6).padding(6)
                            }
                        }
                }.buttonStyle(DaoButtonStyle(.row,selected:selected)).accessibilityLabel(Text(section.rawValue)).help(section.rawValue)
            }
            Spacer()
            if compact && player.section == .vault {
                shortcut("锁定隐私库","lock.fill") { player.lock() }
            }
            shortcut("听歌统计","chart.bar.fill") { player.showSettings(.history) }
            shortcut("系统设置","gearshape") { player.showSettings() }
            shortcut("打开数据目录","folder") { NSWorkspace.shared.open(player.data) }
                .foregroundColor(.secondary)
        }.padding(.vertical,18).padding(.horizontal,compact ? 10 : 18)
            .frame(width:compact ? 64 : 184).background(Color.black.opacity(0.21))
    }

    private func shortcut(_ title:String,_ icon:String,action:@escaping () -> Void) -> some View {
        Button(action:action) {
            if compact {
                Image(systemName:icon).frame(width:44,height:36).contentShape(Rectangle())
            } else {
                HStack(spacing:12) {
                    Image(systemName:icon).frame(width:20)
                    Text(title).lineLimit(1)
                    Spacer(minLength:0)
                }.padding(.horizontal,12).frame(height:36).contentShape(Rectangle())
            }
        }.buttonStyle(DaoButtonStyle(.row)).accessibilityLabel(Text(title)).help(title)
    }

    private var header: some View {
        HStack(spacing:12) {
            Text(player.section.rawValue).font(.system(size:27,weight:.bold,design:.rounded))
            if player.section == .music || player.section == .video {
                Text(player.section == .music ? "\(player.music.count) 首" : "\(player.videos.count) 部")
                    .font(.caption.weight(.medium)).foregroundColor(mint)
                    .padding(.horizontal,9).padding(.vertical,5).background(mint.opacity(0.09),in:Capsule())
            }
            Spacer()
            if player.section != .ai && (player.section != .vault || player.unlocked) {
                LibrarySearch(section:player.section,value:$player.search).id(player.section)
                Button {
                    if player.section == .music { player.refreshMusic() }
                    else { player.refresh(force:true) }
                } label: { Image(systemName:"arrow.clockwise") }
                    .buttonStyle(DaoButtonStyle(.tool)).help("刷新")
            }
            if player.section == .vault && player.unlocked {
                Menu("从视频库移入") {
                    ForEach(player.videos) { video in
                        Button(video.title) { player.transfer(video) }.disabled(video.row.flag("missing"))
                    }
                }.frame(width:135).disabled(player.busy || player.videos.isEmpty || player.task.flag("pending"))
                Button("锁定") { player.lock() }.buttonStyle(DaoButtonStyle(.secondary))
            } else if player.section == .video || player.section == .music {
                if player.section == .video {
                    Button { player.openCamera() } label: {
                        Label(player.savingRecording == nil ? "录像" : "录像入库中…",
                              systemImage:player.savingRecording == nil ? "video.fill" : "hourglass")
                            .font(.system(size:13,weight:.semibold))
                    }.buttonStyle(DaoButtonStyle(.secondary)).disabled(player.busy || player.camera != nil || player.savingRecording != nil)
                        .help("录制摄像头画面与麦克风声音，停止后保存到视频库")
                }
                Button { player.pick(musicOnly:player.section == .music) } label: {
                    Label(player.section == .video ? "移入视频" : "添加音乐",systemImage:"plus")
                        .font(.system(size:13,weight:.semibold))
                }.buttonStyle(DaoButtonStyle(.primary)).disabled(player.busy)
            }
        }
    }

    private var library: some View {
        let items = player.items
        return ScrollView {
            LazyVStack(spacing:7) {
                ForEach(items) { item in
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
                        }.buttonStyle(DaoButtonStyle(.row)).disabled(player.busy || item.row.flag("missing"))
                        if item.kind == "vault" {
                            Button { player.transfer(item) } label: { Image(systemName:"lock.open") }
                                .buttonStyle(DaoButtonStyle(.tool)).help("移回普通库").disabled(player.busy)
                        }
                    }.padding(10).background(player.playing?.id == item.id ? mint.opacity(0.11) : panel,
                                            in:RoundedRectangle(cornerRadius:12))
                }
            }
            if items.isEmpty {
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
                if player.busy {
                    ink.overlay(ProgressView())
                } else if player.playing == nil {
                    LibrarySpotlight(player:player)
                } else if player.playing?.kind == "music" {
                    MusicStage(player:player)
                }
                if (player.playing?.kind == "video" || player.playing?.kind == "vault") && !player.picture {
                    VideoGestures(player:player)
                        .id(player.playing?.id)
                        .frame(maxWidth:.infinity,maxHeight:.infinity)
                }
                if player.picture {
                    Button("返回主窗口") { player.floating?.closePicture() }.buttonStyle(DaoButtonStyle(.primary))
                }
                if player.playing?.kind != "music" && player.options.showCaptions && !player.line.isEmpty && !player.picture {
                    VStack {
                        Spacer()
                        VideoCaption(player:player).font(.system(size:CGFloat(player.options.captionSize),weight:.medium)).multilineTextAlignment(.center)
                            .lineLimit(5).minimumScaleFactor(0.65)
                            .foregroundColor(.white).padding(9)
                            .background(Color.black.opacity(player.options.captionOpacity),in:RoundedRectangle(cornerRadius:9))
                    }.padding(.horizontal,20).padding(.bottom,CGFloat(player.options.captionBottom) + (player.immersive && player.controlsVisible ? 96 : 0)).allowsHitTesting(false)
                }
            }.clipShape(RoundedRectangle(cornerRadius:player.immersive || player.musicFocus ? 0 : 20))
                .overlay(RoundedRectangle(cornerRadius:player.immersive || player.musicFocus ? 0 : 20).strokeBorder(Color.white.opacity(0.075),lineWidth:1).allowsHitTesting(false))
            if !player.immersive && !player.musicFocus && player.playing != nil {
              HStack(spacing:6) {
                if player.playing?.kind == "music" {
                    Button { player.showSettings(.audio) } label: { Label("音效",systemImage:"slider.vertical.3") }
                } else {
                    Text(player.detail).font(.caption).foregroundColor(.secondary).lineLimit(1)
                }
                Spacer()
                if player.playing?.kind == "music" {
                    LyricsButton(player:player)
                    Button { player.floating?.showMini() } label: { Image(systemName:"pip.enter") }
                        .help("迷你播放器")
                }
                if player.playing?.isPublic == true {
                    Button { player.queueShown = false; player.showTranscript.toggle() } label: {
                        Image(systemName:player.showTranscript ? "sidebar.left" : "captions.bubble")
                    }.buttonStyle(DaoButtonStyle(.tool,selected:player.showTranscript))
                        .help(player.showTranscript ? "关闭全文" : "字幕全文与选轨")
                }
                if player.playing?.kind == "video" {
                    CaptureMenu(player:player)
                    Button { player.floating?.togglePicture() } label: {
                        Image(systemName:player.picture ? "pip.exit" : "pip.enter")
                    }.help("切换画中画 ⌘P")
                }
                if let item = player.playing, item.isPublic {
                    Button { player.beginEditing() } label: {
                        Image(systemName:"square.and.pencil")
                    }.help("编辑字幕或歌词")
                    Button { player.runTask() } label: {
                        Label(item.kind == "music" ? "识别歌词" : "生成字幕",systemImage:"sparkles")
                    }.buttonStyle(DaoButtonStyle(.secondary,selected:true))
                }
              }.buttonStyle(DaoButtonStyle(.tool))
            }
        }.frame(minWidth:360,maxWidth:.infinity,maxHeight:.infinity)
    }

    private var passwordForm: some View {
        VStack(alignment:.leading,spacing:14) {
            Image(systemName:"lock.shield.fill").font(.largeTitle).foregroundColor(mint)
            Text(player.exists == false ? "设置隐私库密码" : "解锁隐私库").font(.title3.bold())
            if player.exists != nil {
                SecureField("至少 10 个字符",text:$player.password).textFieldStyle(.roundedBorder)
                    .focused($passwordFocused).disabled(player.busy)
                    .onAppear { passwordFocused = !player.busy }
                    .onChange(of:player.busy) { busy in passwordFocused = !busy && !player.unlocked }
                if player.exists == false {
                    SecureField("再次输入密码",text:$player.confirmation).textFieldStyle(.roundedBorder)
                    Text("忘记密码将无法恢复，请妥善保管。").foregroundColor(.secondary)
                }
                Button(player.exists == false ? "创建" : "解锁") { player.unlock() }
                    .buttonStyle(DaoButtonStyle(.primary)).keyboardShortcut(.defaultAction).disabled(player.busy || player.password.count < 10)
            }
            if player.exists == true { BiometryControls(player:player,access:player.biometry) }
            Text("切换应用或离开隐私库时自动锁定。").font(.caption).foregroundColor(.secondary)
        }.padding(22).frame(width:300).background(panel,in:RoundedRectangle(cornerRadius:16))
            .onReceive(NotificationCenter.default.publisher(for:NSApplication.didBecomeActiveNotification)) { _ in
                guard !player.unlocked, !player.busy else { return }
                player.biometry.refreshAvailability()
                passwordFocused = true
            }
    }

    private var models: some View { ModelCenter(player:player) }

}

@MainActor
private struct Transport: View {
    let timeline: Timeline
    @ObservedObject var player: Player
    var body: some View {
        VStack(spacing:5) {
            ScrubBar(timeline:timeline,player:player)
            HStack(spacing:20) {
                HStack(spacing:11) {
                    if player.playing?.kind == "music" {
                        AlbumArt(image:player.cover,size:44)
                    } else {
                        Image(systemName:player.playing?.kind == "vault" ? "lock.fill" : "film")
                            .foregroundColor(mint).frame(width:44,height:44).background(panel,in:RoundedRectangle(cornerRadius:11))
                    }
                    VStack(alignment:.leading,spacing:4) {
                        Text(player.playing?.title ?? "DaoWave").font(.headline).lineLimit(1)
                        Text(player.playing == nil ? "尚未播放" : player.playing?.kind == "music" ? player.detail :
                             player.playing?.kind == "vault" ? "隐私库" : "视频库")
                            .font(.caption).foregroundColor(.secondary).lineLimit(1)
                    }
                }.frame(maxWidth:.infinity,alignment:.leading)
                HStack(spacing:8) {
                    Button { player.skip(-1) } label: { Image(systemName:"gobackward") }
                        .help(player.acceptsVideoInput ? "后退 \(player.options.seekSeconds) 秒  ←" : "后退")
                    Button { player.advance(-1) } label: { Image(systemName:"backward.end.fill") }
                        .disabled(!player.canAdvance(-1)).help("上一首或上一集")
                    Button { player.control("pause",!player.paused) } label: {
                        Image(systemName:player.paused ? "play.fill" : "pause.fill")
                            .font(.system(size:18,weight:.bold)).offset(x:player.paused ? 1 : 0)
                    }.buttonStyle(DaoButtonStyle(.play)).keyboardShortcut(.space,modifiers:[])
                        .help(player.paused ? "播放  空格" : "暂停  空格")
                    Button { player.advance(1) } label: { Image(systemName:"forward.end.fill") }
                        .disabled(!player.canAdvance(1)).help("下一首或下一集")
                    Button { player.skip(1) } label: { Image(systemName:"goforward") }
                        .help(player.acceptsVideoInput ? "前进 \(player.options.seekSeconds) 秒  →" : "前进")
                }.font(.system(size:16,weight:.medium))
                tools.frame(maxWidth:.infinity,alignment:.trailing)
            }
        }.buttonStyle(DaoButtonStyle(.tool)).padding(.horizontal,24).padding(.top,6).padding(.bottom,13)
            .background(Color.white.opacity(0.045)).disabled(player.playing == nil)
    }

    private var tools: some View {
        HStack(spacing:5) {
            RateMenu(player:player)
            PlaybackTools(player:player)
            Button { player.mute() } label: {
                Image(systemName:player.volume == 0 ? "speaker.slash.fill" : "speaker.wave.2.fill")
            }.help("静音或恢复")
            VolumeControl(player:player).frame(width:68)
            Button { player.stopPlayback() } label: { Image(systemName:"stop.fill") }.help("停止并保存播放位置")
            Button { NSApp.keyWindow?.toggleFullScreen(nil) } label: {
                Image(systemName:"arrow.up.left.and.arrow.down.right")
            }.help("切换全屏")
        }.font(.system(size:14,weight:.medium))
    }
}

// Slider drags update just this view until the user commits the volume.
@MainActor
private struct VolumeControl: View {
    @ObservedObject var player: Player
    @State private var pending: Double?
    @State private var dragging = false
    var body: some View {
        Slider(value:Binding(get:{ pending ?? player.volume },set:{ level in
            if dragging { pending = level }
            else { player.setVolume(level) }
        }),in:0...1) { editing in
            dragging = editing
            if !editing, let level = pending {
                pending = nil
                player.setVolume(level)
            }
        }.accessibilityLabel("音量")
    }
}

@MainActor
private struct ScrubBar: View {
    @ObservedObject var timeline: Timeline
    @ObservedObject var player: Player
    @State private var hovering = false

    var body: some View {
        HStack(spacing:14) {
            Text(clockText(timeline.position)).foregroundColor(mint)
            GeometryReader { geo in
                let width = max(1,geo.size.width)
                let idle = player.paused || timeline.scrubbing || !player.stageVisible ||
                    (player.immersive && !player.controlsVisible)
                TimelineView(.animation(minimumInterval:1.0/30,paused:idle)) { _ in
                    let elapsed = width*CGFloat(min(1,timeline.estimate(paused:idle)/max(0.01,player.duration)))
                    ZStack(alignment:.leading) {
                        Capsule().fill(Color.white.opacity(0.14)).frame(height:4)
                        Capsule().fill(LinearGradient(colors:[Color.cyan,mint],startPoint:.leading,endPoint:.trailing))
                            .frame(width:elapsed,height:4)
                        if let start = player.loopStart { marker(start,width) }
                        if let end = player.loopEnd { marker(end,width) }
                        Circle().fill(Color.white).frame(width:10,height:10)
                            .scaleEffect(hovering || timeline.scrubbing ? 1.25 : 0.8).offset(x:elapsed-5)
                    }
                }.frame(width:width,height:20,alignment:.leading).contentShape(Rectangle())
                    .onHover { hovering = $0 }
                    .gesture(DragGesture(minimumDistance:0)
                        .onChanged { value in
                            if !timeline.scrubbing { timeline.scrubbing = true }
                            timeline.position = player.duration*Double(min(1,max(0,value.location.x/width)))
                        }.onEnded { value in
                            timeline.scrubbing = false
                            player.revealControls()
                            player.control("seek",player.duration*Double(min(1,max(0,value.location.x/width))))
                        })
            }.frame(height:20)
                .background {
                    if player.playing?.kind == "video", !player.picture {
                        HoverFrames(player:player).id(player.playing?.id)
                    }
                }
                .accessibilityElement().accessibilityLabel("播放位置").accessibilityValue(clockText(timeline.position))
                .accessibilityAdjustableAction { direction in player.skip(direction == .increment ? 1 : -1) }
            Text(clockText(player.duration)).foregroundColor(.secondary)
        }.font(.caption.monospacedDigit())
    }
    private func marker(_ seconds:Double,_ width:CGFloat) -> some View {
        Capsule().fill(Color.orange).frame(width:3,height:12)
            .offset(x:width*CGFloat(seconds/max(player.duration,0.01))-1.5)
    }
}

// Keep keystrokes local so the library and player do not re-filter while the
// user is still typing. Enter and clear take effect immediately.
private struct LibrarySearch: View {
    let section: SectionID
    @Binding var value: String
    @State private var draft = ""

    var body: some View {
        HStack(spacing:7) {
            Image(systemName:"magnifyingglass").foregroundColor(.secondary)
            TextField(section == .music ? "搜索歌曲、歌手或专辑" : (section == .video ? "搜索名称 · 台词模式搜字幕" : "搜索名称"),text:$draft)
                .textFieldStyle(.plain).onSubmit { value = draft }
            if !draft.isEmpty {
                Button { draft = ""; value = "" } label: { Image(systemName:"xmark.circle.fill") }.buttonStyle(.plain)
            }
        }.padding(.horizontal,12).frame(maxWidth:214,minHeight:35)
            .background(Color.white.opacity(0.055),in:RoundedRectangle(cornerRadius:10,style:.continuous))
            .overlay(RoundedRectangle(cornerRadius:10,style:.continuous).strokeBorder(Color.white.opacity(0.09)).allowsHitTesting(false))
            .onAppear { draft = value }
            .onChange(of:value) { draft = $0 }
            .task(id:draft) {
                guard value != draft else { return }
                if !draft.isEmpty { try? await Task.sleep(nanoseconds:140_000_000) }
                if !Task.isCancelled { value = draft }
            }
    }
}

@MainActor
private struct VideoCaption: View {
    @ObservedObject var player: Player
    var body: some View {
        if player.options.highlightVideo, let line = player.lyric, player.cues.indices.contains(line.index) {
            let cue = player.cues[line.index]
            VStack(spacing:3) {
                SingingText(text:cue.original,line:line,timeline:player.timeline,paused:player.paused,
                            delay:player.captionDelay,accent:mint)
                if !cue.translation.isEmpty && cue.translation != cue.original { Text(cue.translation) }
            }
        } else { Text(player.line) }
    }
}
