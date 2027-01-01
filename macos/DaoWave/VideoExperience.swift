import SwiftUI
import AppKit
import UniformTypeIdentifiers

@MainActor
struct TranscriptPane: View {
    @ObservedObject var player: Player
    @State private var search = ""
    @State private var matches = [Int]()
    @State private var follow = true
    @State private var favorites = false
    @State private var study: StudyRequest?

    var body: some View {
        VStack(spacing:12) {
            HStack {
                Button { player.showTranscript = false } label: { Image(systemName:"chevron.left") }
                    .buttonStyle(DaoButtonStyle(.tool)).help("返回")
                Text(player.playing?.kind == "music" ? "歌词全文" : "字幕全文").font(.headline)
                Spacer()
                if player.partialTranslation {
                    Button("补译") { player.retryTranslation() }
                }
                Button("跟随") { search = ""; favorites = false; follow = true; filter() }
                    .disabled(follow && search.isEmpty)
            }.buttonStyle(DaoButtonStyle(.secondary)).controlSize(.small)
            if player.playing?.kind == "video" {
                HStack {
                    Button("大纲") { study = StudyRequest(mode:"outline") }
                        .disabled(player.cues.isEmpty || player.previewing)
                    Button(favorites ? "全部" : "收藏") {
                        favorites.toggle()
                        follow = !favorites && search.isEmpty
                        filter()
                    }
                    if player.loopEnd != nil { Button("退出循环") { player.clearLoop() } }
                    Spacer()
                    Toggle("逐词",isOn:$player.options.highlightVideo).toggleStyle(.checkbox)
                }.buttonStyle(DaoButtonStyle(.secondary)).controlSize(.small)
            }
            if player.previewing {
                Label("识别预览 · 尚未保存",systemImage:"waveform").font(.caption).foregroundColor(mint)
            }
            if !player.captionChoices.isEmpty {
                Picker("字幕轨道",selection:Binding(get:{ player.selectedCaption },set:{ player.chooseCaption($0) })) {
                    Text("导入或生成的字幕").tag(0)
                    ForEach(player.captionChoices.indices,id:\.self) { i in
                        let choice = player.captionChoices[i]
                        Text(choice.string("label") + (choice.flag("bilingual") ? " · 双语" : ""))
                            .tag(Int(choice.number("id")))
                    }
                }.disabled(player.edited).labelsHidden()
                if player.edited { Text("正在使用校对稿，还原原稿后可切换轨道。").font(.caption) }
            }
            HStack {
                TextField("搜索原文或译文",text:$search)
                    .onChange(of:search) { value in follow = value.isEmpty && !favorites; filter() }
                Text("\(matches.count) 句").font(.caption).foregroundColor(.secondary)
            }
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(spacing:6) {
                        ForEach(matches,id:\.self) { i in
                            if player.cues.indices.contains(i) {
                                let cue = player.cues[i]
                                Button {
                                    player.jumpToSentence(cue)
                                } label: {
                                    VStack(alignment:.leading,spacing:5) {
                                        Text(clockText(cue.start)).font(.caption.monospacedDigit()).foregroundColor(mint)
                                        Text(cue.original).fixedSize(horizontal:false,vertical:true)
                                        if !cue.translation.isEmpty {
                                            Text(cue.translation).foregroundColor(.secondary).fixedSize(horizontal:false,vertical:true)
                                        }
                                    }.frame(maxWidth:.infinity,alignment:.leading).padding(10)
                                        .background(player.lyric?.start == cue.start ? mint.opacity(0.14) : panel,
                                                    in:RoundedRectangle(cornerRadius:10)).contentShape(Rectangle())
                                }.buttonStyle(.plain)
                                    .overlay(alignment:.topTrailing) {
                                        if player.playing?.kind == "video", !player.previewing {
                                            HStack(spacing:10) {
                                                Button { player.loopSentence(cue) } label: { Image(systemName:"repeat.1") }.help("单句循环")
                                                Button { study = StudyRequest(mode:"sentence",index:i) } label: {
                                                    Image(systemName:"text.magnifyingglass")
                                                }.help("本地 AI 解析")
                                                Button { player.toggleBookmark(cue) } label: {
                                                    Image(systemName:player.bookmarks.contains(cue.milliseconds) ? "star.fill" : "star")
                                                }.help("收藏句子")
                                            }.buttonStyle(.plain).foregroundColor(mint).padding(8)
                                        }
                                    }.id(i)
                                    .contextMenu {
                                        if player.playing?.isPublic == true, !player.previewing,
                                           cue.translation.isEmpty, player.partialTranslation || cue.nonSpeech {
                                            Button("补译这一句") { player.retryTranslation(i) }
                                        }
                                    }
                            }
                        }
                        if matches.isEmpty {
                            Text(player.cues.isEmpty ? "暂无字幕，可导入或生成字幕。" : "没有匹配的句子")
                                .foregroundColor(.secondary).padding(.top,24)
                        }
                    }
                }.onAppear { filter() }
                    .onChange(of:player.cueRevision) { _ in filter() }
                    .onChange(of:player.bookmarks) { _ in if favorites { filter() } }
                    .onChange(of:player.lyric?.start) { _ in center(proxy) }
                    .onChange(of:follow) { _ in center(proxy) }
                    .onChange(of:matches.count) { _ in center(proxy) }
            }
        }.padding(8).frame(minWidth:260,idealWidth:348,maxWidth:400,maxHeight:.infinity)
            .sheet(item:$study) { request in
                StudySheet(player:player,request:request,rows:player.cues)
            }
    }
    private func filter() {
        let rows = Cue.matching(player.cues,query:search)
        matches = favorites ? rows.filter { player.bookmarks.contains(player.cues[$0].milliseconds) } : rows
    }
    private func center(_ proxy:ScrollViewProxy) {
        guard follow, let i = player.lyric?.index else { return }
        proxy.scrollTo(i,anchor:.center)
    }
}

@MainActor
struct VideoGestures: NSViewRepresentable {
    let player: Player
    func makeNSView(context:Context) -> Surface { Surface(player) }
    func updateNSView(_ view:Surface,context:Context) {}
    final class Surface: NSView, NSGestureRecognizerDelegate {
        weak var player: Player?
        private let mediaID: String?
        private var tracking: NSTrackingArea?
        private var target: Double?
        private var pending: DispatchWorkItem?

        init(_ player:Player) {
            self.player = player
            mediaID = player.playing?.id
            super.init(frame:.zero)
            let single = NSClickGestureRecognizer(target:self,action:#selector(click(_:)))
            let double = NSClickGestureRecognizer(target:self,action:#selector(click(_:)))
            double.numberOfClicksRequired = 2
            single.delegate = self
            addGestureRecognizer(single)
            addGestureRecognizer(double)
        }
        required init?(coder:NSCoder) { nil }

        // Let AppKit distinguish a double-click before changing playback.
        func gestureRecognizer(_ gestureRecognizer:NSGestureRecognizer,
                               shouldRequireFailureOf otherGestureRecognizer:NSGestureRecognizer) -> Bool {
            otherGestureRecognizer.view === self &&
                (otherGestureRecognizer as? NSClickGestureRecognizer)?.numberOfClicksRequired == 2
        }

        @objc private func click(_ sender:NSClickGestureRecognizer) {
            guard let window = window, window.isKeyWindow, window.attachedSheet == nil,
                  let player = player, player.acceptsVideoInput, player.playing?.id == mediaID else { return }
            window.makeFirstResponder(nil)
            player.revealControls()
            if sender.numberOfClicksRequired == 2 { window.toggleFullScreen(nil) }
            else { player.control("pause",!player.paused) }
        }

        override func updateTrackingAreas() {
            super.updateTrackingAreas()
            if let tracking = tracking { removeTrackingArea(tracking) }
            let area = NSTrackingArea(rect:.zero,options:[.mouseMoved,.mouseEnteredAndExited,.inVisibleRect,.activeInKeyWindow],owner:self,userInfo:nil)
            addTrackingArea(area)
            tracking = area
        }
        override func mouseMoved(with event:NSEvent) { if player?.immersive == true { player?.revealControls() } }
        override func mouseEntered(with event:NSEvent) { mouseMoved(with:event) }
        override func scrollWheel(with event:NSEvent) {
            guard let player = player, let item = player.playing, event.momentumPhase.isEmpty else { return }
            player.revealControls()
            let x = Double(event.scrollingDeltaX), y = Double(event.scrollingDeltaY)
            if abs(x) > abs(y) {
                let value = min(player.duration,max(0,(target ?? player.timeline.position) + x * (event.hasPreciseScrollingDeltas ? 0.12 : 3)))
                target = value
                pending?.cancel()
                let work = DispatchWorkItem { [weak self, weak player] in
                    defer { self?.target = nil }
                    guard self?.window != nil, let player = player, player.playing?.id == item.id else { return }
                    player.control("seek",value)
                }
                pending = work
                DispatchQueue.main.asyncAfter(deadline:.now()+0.09,execute:work)
            } else if y != 0 {
                player.setVolume(player.volume + y * (event.hasPreciseScrollingDeltas ? 0.002 : 0.04))
            }
        }
    }
}

// Only ordinary library videos are eligible. Decode one frame off the UI and
// playback queues without a persistent preview file or a second audio output.
private enum Stills {
    static let worker: OperationQueue = {
        let q = OperationQueue()
        q.maxConcurrentOperationCount = 1
        q.qualityOfService = .userInitiated
        return q
    }()
    static func decode(_ item:Media,at seconds:Double,small:Bool, job:Operation? = nil) -> Data? {
        guard item.kind == "video", !item.row.string("path").isEmpty,
              let bin = Bundle.main.executableURL?.deletingLastPathComponent() else { return nil }
        let process = Process(), pipe = Pipe()
        process.executableURL = bin.appendingPathComponent("ffmpeg")
        var args = ["-nostdin","-v","error","-protocol_whitelist","file,pipe","-threads","2","-ss",String(max(0,seconds)),
                    "-i",item.row.string("path"),"-map","0:V:0","-frames:v","1","-an","-sn"]
        if small { args += ["-vf","scale=320:180:force_original_aspect_ratio=decrease"] }
        if small, let i = args.firstIndex(of:"-i") { args.insert("-noaccurate_seek",at:i) }
        process.arguments = args + ["-threads","1","-c:v","png","-pix_fmt","rgb24","-f","image2pipe","pipe:1"]
        process.standardOutput = pipe
        process.standardError = FileHandle.nullDevice
        guard job?.isCancelled != true else { return nil }
        do { try process.run() } catch { return nil }
        let cancellation = job?.observe(\.isCancelled, options:[.initial,.new]) { task,_ in
            if task.isCancelled && process.isRunning { process.terminate() }
        }
        defer { cancellation?.invalidate() }
        DispatchQueue.global().asyncAfter(deadline:.now() + (small ? 4 : 20)) {
            if process.isRunning { process.terminate() }
        }
        let bytes = pipe.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        return process.terminationStatus == 0 && !bytes.isEmpty ? bytes : nil
    }
    static func render(_ data:Data,line:String) -> Data? {
        guard !line.isEmpty else { return data }
        guard let source = NSBitmapImageRep(data:data),
              let image = NSBitmapImageRep(bitmapDataPlanes:nil,pixelsWide:source.pixelsWide,pixelsHigh:source.pixelsHigh,
                  bitsPerSample:8,samplesPerPixel:4,hasAlpha:true,isPlanar:false,colorSpaceName:.deviceRGB,bytesPerRow:0,bitsPerPixel:0),
              let context = NSGraphicsContext(bitmapImageRep:image) else { return nil }
        NSGraphicsContext.saveGraphicsState()
        defer { NSGraphicsContext.restoreGraphicsState() }
        NSGraphicsContext.current = context
        let w = image.size.width, h = image.size.height
        source.draw(in:NSRect(x:0,y:0,width:w,height:h))
        let style = NSMutableParagraphStyle()
        style.alignment = .center
        let text = NSAttributedString(string:line,attributes:[.font:NSFont.systemFont(ofSize:max(10,h*0.039),weight:.semibold),
            .foregroundColor:NSColor.white,.paragraphStyle:style,.backgroundColor:NSColor.black.withAlphaComponent(0.64)])
        let bounds = text.boundingRect(with:NSSize(width:w*0.90,height:h*0.6),options:[.usesLineFragmentOrigin,.usesFontLeading])
        text.draw(with:NSRect(x:w*0.05,y:h*0.055,width:w*0.90,height:ceil(bounds.height)+2),options:[.usesLineFragmentOrigin,.usesFontLeading])
        context.flushGraphics()
        return image.representation(using:.png,properties:[:])
    }
}

@MainActor
struct CaptureMenu: View {
    @ObservedObject var player: Player
    @State private var busy = false
    var body: some View {
        Menu {
            Button("原画截图…") { save(false) }
            Button("带字幕截图…") { save(true) }.disabled(player.line.isEmpty)
        } label: { Image(systemName:"camera") }.menuStyle(.borderlessButton).fixedSize().disabled(busy).help("保存原始分辨率 PNG")
    }
    private func save(_ withText:Bool) {
        guard let item = player.playing, item.kind == "video" else { return }
        let time = player.timeline.position
        let line = withText ? player.line : ""
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.png]
        panel.nameFieldStringValue = "DaoWave-\(Int(time*1000)).png"
        guard panel.runModal() == .OK, let url = panel.url, player.playing?.id == item.id else { return }
        busy = true
        Stills.worker.addOperation {
            let output = Stills.decode(item,at:time,small:false).flatMap { Stills.render($0,line:line) }
            var saved = false
            if let output = output { do { try output.write(to:url,options:.atomic); saved = true } catch {} }
            let success = saved
            DispatchQueue.main.async {
                busy = false
                if player.playing?.id == item.id { player.message = success ? "截图已保存" : "截图失败，请检查文件位置或稍后重试。" }
            }
        }
    }
}

@MainActor
struct HoverFrames: View {
    @ObservedObject var player: Player
    @State private var image: NSImage?
    @State private var seconds: Double?
    @State private var offset = CGFloat.zero
    @State private var pending: DispatchWorkItem?
    @State private var operation: BlockOperation?

    var body: some View {
        GeometryReader { geo in
            Pointer { fraction in
                pending?.cancel()
                operation?.cancel()
                guard let fraction = fraction, let item = player.playing, item.kind == "video" else {
                    seconds = nil; image = nil; return
                }
                let position = min(Double(fraction)*player.duration,max(0,player.duration-0.12))
                offset = max(96,min(geo.size.width-96,geo.size.width*fraction))
                seconds = position
                image = nil
                let job = BlockOperation()
                job.addExecutionBlock { [weak job] in
                    guard job?.isCancelled == false, let data = Stills.decode(item,at:position,small:true,job:job) else { return }
                    DispatchQueue.main.async {
                        if job?.isCancelled == false && player.playing?.id == item.id { image = NSImage(data:data) }
                    }
                }
                operation = job
                let work = DispatchWorkItem { if !job.isCancelled { Stills.worker.addOperation(job) } }
                pending = work
                DispatchQueue.main.asyncAfter(deadline:.now()+0.16,execute:work)
            }
            if let seconds = seconds {
                VStack(spacing:5) {
                    if let image = image { Image(nsImage:image).resizable().scaledToFit().frame(width:174,height:98) }
                    Text(clockText(seconds)).font(.caption.monospacedDigit()).foregroundColor(mint)
                }.padding(7).background(Color.black.opacity(0.9),in:RoundedRectangle(cornerRadius:9))
                    .position(x:offset,y:image == nil ? -21 : -72).allowsHitTesting(false)
            }
        }.onDisappear { pending?.cancel(); operation?.cancel(); image = nil; seconds = nil }
    }

    private struct Pointer: NSViewRepresentable {
        let move: (CGFloat?) -> Void
        func makeNSView(context:Context) -> Tracker { let view = Tracker(); view.move = move; return view }
        func updateNSView(_ view:Tracker,context:Context) { view.move = move }
        final class Tracker:NSView {
            var move: ((CGFloat?) -> Void)?
            private var tracking: NSTrackingArea?
            override func hitTest(_ point:NSPoint) -> NSView? { nil }
            override func updateTrackingAreas() {
                super.updateTrackingAreas()
                if let tracking = tracking { removeTrackingArea(tracking) }
                let area = NSTrackingArea(rect:.zero,options:[.mouseMoved,.mouseEnteredAndExited,.activeInKeyWindow,.inVisibleRect],owner:self,userInfo:nil)
                addTrackingArea(area); tracking = area
            }
            override func mouseEntered(with event:NSEvent) { mouseMoved(with:event) }
            override func mouseMoved(with event:NSEvent) {
                move?(min(1,max(0,convert(event.locationInWindow,from:nil).x/max(1,bounds.width))))
            }
            override func mouseExited(with event:NSEvent) { move?(nil) }
        }
    }
}
