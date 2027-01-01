import AppKit
import SwiftUI
import AVFoundation
import ImageIO

// Keep the playback handle, queue and clock in the main Player. The panels are
// additional views of that state, never additional playback sessions.
@MainActor
final class FloatingPlayers: NSObject, NSWindowDelegate {
    private let main: NSWindow
    private let player: Player
    private var picturePanel: PicturePanel?
    private var systemPicture: SystemPicture?
    private var mini: NSPanel?
    private var lyrics: NSPanel?
    private var resumeMini = false
    private let defaults = UserDefaults.standard

    init(main:NSWindow, player:Player) {
        self.main = main
        self.player = player
        super.init()
        NotificationCenter.default.addObserver(self, selector:#selector(screensChanged(_:)),
            name:NSApplication.didChangeScreenParametersNotification,object:nil)
    }

    private func panel<Content:View>(_ key:String, size:NSSize, content:Content) -> NSPanel {
        let p = NSPanel(contentRect:NSRect(origin:.zero,size:size),styleMask:[.borderless,.nonactivatingPanel],
                        backing:.buffered,defer:false)
        p.identifier = NSUserInterfaceItemIdentifier(key)
        p.isReleasedWhenClosed = false
        p.isFloatingPanel = true
        p.level = .floating
        p.hidesOnDeactivate = false
        p.isOpaque = false
        p.backgroundColor = .clear
        p.hasShadow = true
        p.isMovableByWindowBackground = true
        p.collectionBehavior = [.canJoinAllSpaces,.fullScreenAuxiliary,.ignoresCycle]
        p.appearance = NSAppearance(named:.darkAqua)
        p.contentView = NSHostingView(rootView:content.frame(width:size.width,height:size.height)
            .preferredColorScheme(.dark).accentColor(mint))
        p.setContentSize(size)
        p.contentMinSize = size
        p.contentMaxSize = size
        position(p)
        p.delegate = self
        return p
    }

    private func position(_ p:NSPanel) {
        guard let key = p.identifier?.rawValue, let screen = main.screen ?? NSScreen.main else { return }
        let area = screen.visibleFrame
        let size = p.frame.size
        var origin = NSPoint(x:area.midX-size.width/2,y:area.minY+52)
        if key == "DaoWave.mini" { origin = NSPoint(x:area.maxX-size.width-24,y:area.maxY-size.height-24) }
        if let saved = defaults.string(forKey:key) {
            let point = NSPointFromString(saved)
            if NSScreen.screens.contains(where: { $0.visibleFrame.contains(NSRect(origin:point,size:size)) }) {
                origin = point
            }
        }
        p.setFrameOrigin(origin)
    }

    func windowDidMove(_ notification: Notification) {
        if let p = notification.object as? NSPanel, let key = p.identifier?.rawValue {
            defaults.set(NSStringFromPoint(p.frame.origin),forKey:key)
        }
    }

    @objc private func screensChanged(_ notification:Notification) {
        if let mini = mini { position(mini) }
        if let lyrics = lyrics { position(lyrics) }
    }

    func showMini() {
        guard player.playing?.kind == "music", !player.editorPresented else { return }
        if main.styleMask.contains(.fullScreen) {
            resumeMini = true
            main.toggleFullScreen(nil)
            return
        }
        if mini == nil {
            mini = panel("DaoWave.mini",size:NSSize(width:414,height:156),
                         content:MiniPlayer(player:player,timeline:player.timeline))
        }
        guard let mini = mini else { return }
        mini.orderFrontRegardless()
        if mini.isVisible { main.orderOut(nil) }
    }

    func didExitFullscreen() {
        if resumeMini { resumeMini = false; showMini() }
    }

    func togglePicture() {
        if picturePanel != nil || systemPicture != nil { closePicture(); return }
        guard player.playing?.kind == "video", !player.editorPresented else { return }
        if player.desktop.systemPicture && player.renderer != nil {
            let pip = SystemPicture()
            systemPicture = pip
            pip.start(player) { [weak self, weak pip] fallback in
                guard let self = self, let pip = pip, self.systemPicture === pip else { return }
                self.closePicture()
                if fallback { self.showPicturePanel() }
            }
        } else { showPicturePanel() }
    }

    private func showPicturePanel() {
        guard player.playing?.kind == "video", !player.editorPresented else { return }
        let overlay = PicturePanel(player)
        overlay.show()
        if player.picture { picturePanel = overlay }
    }

    func closePicture() {
        systemPicture?.dismiss()
        systemPicture = nil
        picturePanel?.dismiss()
        picturePanel = nil
    }

    func returnToMain() {
        closePicture()
        showWindow()
    }

    func showWindow() {
        resumeMini = false
        if main.isMiniaturized { main.deminiaturize(nil) }
        main.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps:true)
        mini?.orderOut(nil)
    }

    func toggleLyrics() {
        guard player.playing?.kind == "music", !player.editorPresented else { return }
        defaults.set(!player.lyricsVisible,forKey:"DaoWave.showLyrics")
        syncLyrics()
    }

    func applyLyricsLock() { lyrics?.ignoresMouseEvents = player.lyricsPassThrough }

    func syncLyrics() {
        let show = player.playing?.kind == "music" && defaults.bool(forKey:"DaoWave.showLyrics")
        if show {
            if lyrics == nil {
                let width = min(820,(main.screen ?? NSScreen.main)?.visibleFrame.width ?? 820)
                lyrics = panel("DaoWave.lyrics",size:NSSize(width:width,height:158),
                               content:DesktopLyrics(player:player,timeline:player.timeline))
            }
            lyrics?.ignoresMouseEvents = player.lyricsPassThrough
            lyrics?.orderFrontRegardless()
        } else { lyrics?.orderOut(nil) }
        player.lyricsVisible = show && lyrics?.isVisible == true
        if !show && player.lyricsPassThrough { player.lyricsPassThrough = false }
    }

    func suspend(restore:Bool = true) {
        resumeMini = false
        lyrics?.orderOut(nil)
        player.lyricsVisible = false
        if player.lyricsPassThrough { player.lyricsPassThrough = false }
        if restore && mini?.isVisible == true { returnToMain() }
        else { mini?.orderOut(nil) }
        // Discard music-only observers before revealing anything from the vault.
        mini?.contentView = nil
        lyrics?.contentView = nil
        mini = nil
        lyrics = nil
    }

    func windowShouldClose(_ sender:NSWindow) -> Bool {
        if sender === mini { returnToMain() }
        if sender === lyrics { toggleLyrics() }
        return false
    }
}

enum Artwork {
    // Decode only a display-sized image, never an entire full-resolution scan.
    static func load(path:String,custom:String = "",pixels:Int = 640) async -> CGImage? {
        if !custom.isEmpty, let image = thumbnail(URL(fileURLWithPath:custom),pixels:pixels) { return image }
        guard (path as NSString).isAbsolutePath else { return nil }
        let asset = AVURLAsset(url:URL(fileURLWithPath:path), options:[
            AVURLAssetReferenceRestrictionsKey: AVAssetReferenceRestrictions.forbidAll.rawValue
        ])
        guard let items = try? await asset.load(.commonMetadata) else { return nil }
        for item in items where item.commonKey == .commonKeyArtwork {
            guard !Task.isCancelled, let bytes = try? await item.load(.dataValue),
                  bytes.count <= 24 << 20,
                  let source = CGImageSourceCreateWithData(bytes as CFData,nil) else { continue }
            let options:[CFString:Any] = [kCGImageSourceCreateThumbnailFromImageAlways:true,
                kCGImageSourceThumbnailMaxPixelSize:pixels,kCGImageSourceCreateThumbnailWithTransform:true]
            if let image = CGImageSourceCreateThumbnailAtIndex(source,0,options as CFDictionary) { return image }
        }
        return nil
    }
}

private final class DragRegion: NSView {
    override func mouseDown(with event:NSEvent) { window?.performDrag(with:event) }
    override var acceptsFirstResponder: Bool { false }
}

private struct DragHandle: NSViewRepresentable {
    func makeNSView(context:Context) -> DragRegion { DragRegion() }
    func updateNSView(_ nsView:DragRegion,context:Context) {}
}

struct AlbumArt: View {
    let image: NSImage?
    let size: CGFloat
    var body: some View {
        ZStack {
            LinearGradient(colors:[mint.opacity(0.44),Color(red:0.08,green:0.11,blue:0.17)],startPoint:.topLeading,endPoint:.bottomTrailing)
            if let image = image {
                Image(nsImage:image).resizable().scaledToFill()
            } else {
                Circle().stroke(Color.white.opacity(0.18),lineWidth:size*0.08).padding(size*0.12)
                Image(systemName:"music.note").font(.system(size:size*0.26,weight:.medium)).foregroundColor(mint)
            }
        }.frame(width:size,height:size).clipShape(RoundedRectangle(cornerRadius:min(size*0.15,18)))
    }
}

@MainActor
private struct MiniPlayer: View {
    @ObservedObject var player: Player
    @ObservedObject var timeline: Timeline
    var body: some View {
        VStack(spacing:8) {
            HStack(spacing:12) {
                AlbumArt(image:player.cover,size:56).overlay(DragHandle()).help("拖动封面移动窗口")
                VStack(alignment:.leading,spacing:5) {
                    Text(player.playing?.title ?? "正在切换…").font(.headline).lineLimit(1)
                    Text(player.detail).font(.caption).foregroundColor(.secondary).lineLimit(1)
                }
                Spacer(minLength:4)
                Button { player.floating?.returnToMain() } label: {
                    Image(systemName:"arrow.up.left.and.arrow.down.right").padding(7)
                }.help("返回主窗口")
            }
            Text(player.lyric?.primary ?? " ").lineLimit(1).foregroundColor(mint)
                .frame(maxWidth:.infinity,alignment:.leading).font(.system(size:14,weight:.medium))
            HStack(spacing:6) {
                Button { player.advance(-1) } label: { Image(systemName:"backward.end.fill") }
                Button { player.control("pause",!player.paused) } label: {
                    Image(systemName:player.paused ? "play.fill" : "pause.fill")
                }.buttonStyle(DaoButtonStyle(.play))
                Button { player.advance(1) } label: { Image(systemName:"forward.end.fill") }
                Slider(value:$timeline.position,in:0...max(1,player.duration)) { editing in
                    timeline.scrubbing = editing
                    if !editing { player.control("seek",timeline.position) }
                }
                Text(clockText(timeline.position)).font(.caption.monospacedDigit())
                LyricsButton(player:player)
            }.disabled(player.busy)
        }.buttonStyle(DaoButtonStyle(.tool)).controlSize(.small).padding(.horizontal,17).frame(maxWidth:.infinity,maxHeight:.infinity)
            .background(ink.opacity(0.97),in:RoundedRectangle(cornerRadius:20))
            .overlay(RoundedRectangle(cornerRadius:20).strokeBorder(Color.white.opacity(0.12)))
    }
}

@MainActor
struct LyricsButton: View {
    @ObservedObject var player: Player
    var body: some View {
        Button { player.floating?.toggleLyrics() } label: {
            Image(systemName:player.lyricsVisible ? "captions.bubble.fill" : "captions.bubble")
                .foregroundColor(player.lyricsVisible ? mint : Color.primary)
        }.buttonStyle(DaoButtonStyle(.tool,selected:player.lyricsVisible)).help("桌面歌词")
    }
}

@MainActor
private struct DesktopLyrics: View {
    @ObservedObject var player: Player
    @ObservedObject var timeline: Timeline
    @AppStorage("DaoWave.lyrics.twoLines") private var doubleLine = true
    @AppStorage("DaoWave.lyrics.size") private var size = 32.0
    @AppStorage("DaoWave.lyrics.opacity") private var opacity = 0.36
    @AppStorage("DaoWave.lyrics.font") private var family = ""
    @AppStorage("DaoWave.lyrics.tint") private var tint = "青玉"
    @AppStorage("DaoWave.lyrics.shadow") private var depth = 3.0
    @AppStorage("DaoWave.lyrics.tracking") private var spacing = 0.0
    private var accent: Color {
        switch tint {
        case "月白": return .white
        case "琥珀": return Color(red:1,green:0.79,blue:0.40)
        case "晴空": return Color(red:0.47,green:0.82,blue:1)
        case "桃花": return Color(red:1,green:0.60,blue:0.77)
        default: return mint
        }
    }
    @AppStorage("DaoWave.lyrics.progress") private var progress = true
    @State private var hovered = false
    @State private var settings = false
    @State private var fonts: [String] = []

    private func font(_ scale:Double) -> Font {
        family.isEmpty ? .system(size:size*scale,weight:.semibold,design:.rounded) :
            .custom(family,size:size*scale)
    }

    private var options: some View {
        VStack(alignment:.leading,spacing:12) {
            Toggle("双行歌词",isOn:$doubleLine)
            Toggle("随播放进度高亮",isOn:$progress)
            Picker("字体",selection:$family) {
                Text("系统圆体").tag("")
                ForEach(fonts,id:\.self) { face in Text(face).tag(face) }
            }
            Slider(value:$size,in:18...48,step:1) { Text("字号") }
            Picker("高亮",selection:$tint) {
                ForEach(["青玉","月白","琥珀","晴空","桃花"],id:\.self) { Text($0) }
            }
            Slider(value:$spacing,in:0...6,step:0.5) { Text("字距") }
            Slider(value:$depth,in:0...8,step:0.5) { Text("阴影") }
            Slider(value:$opacity,in:0...0.95) { Text("底色") }
        }.padding(16).frame(width:268)
    }

    var body: some View {
        let primary = player.lyric?.primary ?? " "
        VStack(spacing:4) {
            HStack(spacing:16) {
                Spacer()
                Image(systemName:"arrow.up.and.down.and.arrow.left.and.right").padding(4).overlay(DragHandle()).help("拖动这里移动歌词")
                Button { hovered = false; player.lyricsPassThrough = true } label: {
                    Image(systemName:"lock")
                }.help("开启鼠标穿透，可在播放器菜单或用 ⇧⌘Y 解锁")
                Button {
                    fonts = NSFontManager.shared.availableFontFamilies.sorted { $0.localizedStandardCompare($1) == .orderedAscending }
                    settings.toggle()
                } label: { Image(systemName:"textformat.size") }
                    .popover(isPresented:$settings) { options }
                Button { player.floating?.toggleLyrics() } label: { Image(systemName:"xmark") }.help("关闭桌面歌词")
            }.buttonStyle(.plain).opacity(!player.lyricsPassThrough && (hovered || settings) ? 1 : 0).frame(height:22)
            Group {
                if progress, let line = player.lyric {
                    SingingText(text:primary,line:line,timeline:timeline,paused:player.paused,
                                delay:player.captionDelay,accent:accent)
                } else { Text(verbatim:primary).foregroundColor(accent) }
            }.font(font(1)).tracking(spacing).lineLimit(1).minimumScaleFactor(0.45)
                .shadow(color:.black,radius:depth,y:1).overlay(DragHandle())
            if doubleLine {
                Text(player.lyric?.secondary ?? " ").font(font(0.72)).lineLimit(1).minimumScaleFactor(0.45)
                    .tracking(spacing).foregroundColor(.white.opacity(0.86)).shadow(color:.black,radius:depth,y:1)
            }
            Spacer(minLength:4)
        }.padding(.horizontal,20).padding(.top,9).frame(maxWidth:.infinity,maxHeight:.infinity)
            .background(Color.black.opacity(hovered && !player.lyricsPassThrough ? max(0.6,opacity) : opacity),in:RoundedRectangle(cornerRadius:18))
            .contentShape(Rectangle()).onHover { hovered = $0 }
    }
}
