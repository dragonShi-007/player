import AppKit
import Combine

final class Timeline: ObservableObject {
    @Published var position = 0.0
    var scrubbing = false
}

@MainActor
final class Player: ObservableObject {
    let data = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        .appendingPathComponent("com.dao.bilingual-player", isDirectory: true)
    let canvas = NSView()
    @Published var section = SectionID.video
    @Published var search = ""
    @Published var videos = [Media]()
    @Published var music = [Media]()
    @Published var lists = [SongList]()
    private let scanner = MusicScanner()
    private var scanID = 0
    @Published var secrets = [Media]()
    @Published var playing: Media?
    @Published var paused = true
    let timeline = Timeline()
    @Published var duration = 0.0
    @Published var volume = UserDefaults.standard.object(forKey: "volume") as? Double ?? 0.8

    weak var floating: FloatingPlayers?
    private let systemPlayback = SystemPlayback()
    @Published var lyricsVisible = false
    @Published var cover: NSImage?
    private var coverTask: Task<Void,Never>?
    @Published var lyric: LyricDisplay?
    var line: String { lyric?.line ?? "" }
    @Published var detail = ""
    @Published var message = ""
    @Published var busy = false
    @Published var unlocked = false
    @Published var exists: Bool?
    @Published var task = Object()
    @Published var password = ""
    @Published var confirmation = ""
    private var cues = [Cue]()
    private var epoch: UInt64 = 0
    private var generation = 0
    private var polling = false
    private var fetchingTask = false
    private var ended = false
    private var renderer: FrameRenderer?
    private var timer: Timer?
    private var taskTimer: Timer?
    private var playlist = [Media]()
    private var wasRunning = false
    private weak var transferPrompt: NSAlert?

    var items: [Media] {
        let rows = section == .video ? videos : section == .music ? music : secrets
        return search.isEmpty ? rows : rows.filter { $0.title.localizedCaseInsensitiveContains(search) }
    }

    func start() {
        send(["op":"init", "data":data.path]) { _ in
            self.refresh()
            self.taskState()
        }
        timer = Timer.scheduledTimer(withTimeInterval: 0.20, repeats: true) { [weak self] _ in
            DispatchQueue.main.async { self?.tick() }
        }
        taskTimer = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
            DispatchQueue.main.async {
                if self?.task.flag("running") == true { self?.taskState() }
            }
        }
    }

    func send(_ request: Object, view: UInt = 0, scoped: Bool = false,
              completion: @escaping (Object) -> Void = { _ in }) {
        let token = generation
        let opening = request.string("op") == "open"
        Bridge.send(request, view: view) { [weak self] reply in
            guard let self = self, !scoped || token == self.generation else { return }
            if let error = reply["error"] as? String {
                self.message = error
                if scoped { self.busy = false }
                if opening { self.floating?.suspend() }
                return
            }
            completion(reply["value"] as? Object ?? [:])
        }
    }

    func changeList(_ action:String, name:String = "", value:String = "", neighbor:String = "",
                    done:@escaping () -> Void = {}) {
        send(["op":"playlists","action":action,"name":name,"value":value,"neighbor":neighbor]) { result in
            self.lists = result.rows("lists").map(SongList.init)
            done()
        }
    }

    private func readMusic(_ rows:[Media]) {
        if music.map({ $0.id }) != rows.map({ $0.id }) { music = rows }
        guard section == .music else { return }
        scanID += 1
        let token = scanID
        scanner.scan(rows,directory:data.appendingPathComponent("music")) { [weak self] tracks in
            guard let self = self, self.scanID == token else { return }
            self.music = tracks
            if let current = self.playing, current.kind == "music",
               let tagged = tracks.first(where:{ $0.id == current.id }),
               tagged.title != current.title || tagged.album != current.album || tagged.artist != current.artist {
                self.playing = tagged
                if !tagged.artist.isEmpty { self.detail = tagged.artist }
                self.systemPlayback.metadata(self)
            }
        }
    }

    func refresh() {
        if section == .music { changeList("list") }
        send(["op":"library"]) { result in
            self.videos = result.rows("videos").filter { $0.number("deletedAt") == 0 }.map { Media(kind:"video", row:$0) }
            self.readMusic(result.rows("music").map { Media(kind:"music", row:$0) })
        }
        if unlocked {
            send(["op":"vault"], scoped:true) { self.setPrivateRows($0) }
        }
    }

    private func setPrivateRows(_ result: Object) {
        secrets = result.rows("items").map { Media(kind:"vault", row:$0) }
        if result.number("damaged") > 0 { message = "部分加密项目无法读取，请检查存储设备。" }
    }

    func select(_ next: SectionID) {
        if section == next { return }
        if section == .vault { lock() }
        if section == .music { scanID += 1; scanner.cancel() }
        section = next
        search = ""
        message = ""
        if next == .vault {
            reset()
            send(["op":"stop"])
            checkVault()
        } else if next == .ai { taskState() }
        else { refresh() }
    }

    private func checkVault() {
        exists = nil
        send(["op":"vaultInfo"], scoped:true) { self.exists = $0.flag("exists") }
    }

    func unlock() {
        guard let exists = exists, !busy else { return }
        if !exists && password != confirmation { message = "两次输入的密码不一致"; return }
        busy = true
        message = ""
        send(["op":"unlock", "epoch":epoch, "password":password, "setup":!exists], scoped:true) { result in
            self.busy = false
            self.unlocked = true
            self.exists = true
            self.setPrivateRows(result)
        }
        password = ""
        confirmation = ""
    }

    func lock() {
        guard section == .vault else { return }
        epoch = dao_revoke()
        if transferPrompt != nil { NSApp.abortModal() }
        reset()
        password = ""
        confirmation = ""
        search = ""
        secrets = []
        unlocked = false
        send(["op":"lock"])
        checkVault()
    }

    func transfer(_ item: Media) {
        guard unlocked, !busy else { return }
        let restoring = item.kind == "vault"
        let alert = NSAlert()
        alert.messageText = restoring ? "移回普通视频库？" : "移入隐私库？"
        alert.informativeText = restoring ? "视频和字幕将以明文保存在普通库中。" : "验证加密副本后将移除普通库中的原片和关联字幕。"
        let field = NSSecureTextField(frame:NSRect(x:0,y:0,width:260,height:24))
        if restoring {
            field.placeholderString = "再次输入隐私库密码"
            alert.accessoryView = field
            alert.window.initialFirstResponder = field
        }
        alert.addButton(withTitle:"确认移动")
        alert.addButton(withTitle:"取消")
        transferPrompt = alert
        defer { transferPrompt = nil; field.stringValue = "" }
        guard alert.runModal() == .alertFirstButtonReturn, unlocked else { return }
        reset()
        busy = true
        send(["op":restoring ? "restore" : "encrypt", "id":item.id, "password":field.stringValue], scoped:true) { result in
            if restoring && !result.flag("removed") { self.message = "已恢复普通库副本，隐私库原件未能移除。" }
            self.busy = false
            self.refresh()
        }
    }

    func pick(musicOnly: Bool) {
        guard !busy else { return }
        select(musicOnly ? .music : .video)
        let panel = NSOpenPanel()
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = musicOnly
        panel.allowedFileTypes = musicOnly ? ["mp3", "m4a", "m4b", "aac", "flac", "ogg", "oga", "opus", "wav", "aif", "aiff", "ape", "wma", "wv", "tta", "dsf", "dff", "mid", "midi"]
            : ["mkv","mp4","mov","avi","webm","m4v","ts","mpg","mpeg","flv","wmv","m2ts","rmvb"]
        panel.prompt = musicOnly ? "添加音乐" : "移入视频库"
        panel.message = musicOnly ? "保留原文件，仅记录文件位置。" : "成功解码后会将原文件移动到视频库。"
        guard panel.runModal() == .OK, let url = panel.url else { return }
        if musicOnly {
            for file in panel.urls { send(["op":"link", "path":file.path]) }
            refresh()
        } else {
            play(Media(kind:"import", row:["path":url.path, "name":url.lastPathComponent]))
        }
    }

    private func reset(continuingMusic:Bool = false) {
        systemPlayback.clear()
        if !continuingMusic { floating?.suspend() }
        coverTask?.cancel()
        coverTask = nil
        cover = nil
        generation += 1
        renderer?.stop()
        renderer = nil
        canvas.subviews.forEach { $0.isHidden = true }
        cues = []
        playlist = []
        playing = nil
        timeline.position = 0
        duration = 0
        paused = true
        ended = false
        timeline.scrubbing = false
        busy = false
        detail = ""
        lyric = nil
        message = ""
    }

    func play(_ item: Media, queue: [Media]? = nil) {
        guard !busy, (item.kind == "vault") == (section == .vault) else { return }
        let sequence = queue ?? items.filter { !$0.row.flag("missing") }
        reset(continuingMusic:item.kind == "music")
        busy = true
        playlist = sequence
        var id: UInt = 0
        if item.kind != "music" {
            let surface = NSView(frame:canvas.bounds)
            surface.autoresizingMask = [.width,.height]
            canvas.addSubview(surface)
            id = UInt(bitPattern:Unmanaged.passRetained(surface).toOpaque())
        }
        send(["op":"open", "kind":item.kind, "path":item.row.string("path"), "id":item.id, "volume":volume],
             view:id, scoped:true) { info in
            self.busy = false
            self.duration = info.number("duration")
            if info.string("output") == "canvas" {
                self.renderer = FrameRenderer(canvas:self.canvas, width:info.number("width"), height:info.number("height"))
            }
            if let row = info["item"] as? Object {
                self.playing = Media(kind:"video", row:row)
                if item.kind == "import" {
                    self.refresh()
                    if let current = self.playing { self.playlist = [current] }
                }
                self.message = row.string("notice")
            } else { self.playing = item }
            if item.kind == "music" {
                let current = self.music.first { $0.id == item.id } ?? item
                self.playing = current
                self.detail = current.artist.isEmpty ? info.string("artist") : current.artist
                self.floating?.syncLyrics()
                self.coverTask = Task { [weak self] in
                    guard let image = await Artwork.load(path:item.id), !Task.isCancelled,
                          let self = self, self.playing?.id == item.id else { return }
                    self.cover = NSImage(cgImage:image,size:.zero)
                    self.systemPlayback.metadata(self)
                }
            }
            else {
                let size = "\(Int(info.number("width"))) × \(Int(info.number("height")))"
                let output = info.string("decoder")
                self.detail = [size, info.string("codec"), output].filter { !$0.isEmpty }.joined(separator:"   ·   ")
            }
            let lyrics = info["lyrics"] as? Object
            self.cues = Cue.read(info["captions"] as? Object ?? [:], lyrics:lyrics?.string("content") ?? "")
            self.update(info["status"] as? Object ?? [:])
            self.systemPlayback.begin(self)
        }
    }

    func canAdvance(_ delta:Int) -> Bool {
        guard let current = playing, let i = playlist.firstIndex(where:{ $0.id == current.id }) else { return false }
        return playlist.indices.contains(i+delta)
    }

    func advance(_ delta: Int) {
        guard let current = playing, let index = playlist.firstIndex(where: { $0.id == current.id }),
              playlist.indices.contains(index+delta) else { return }
        play(playlist[index+delta], queue:playlist)
    }

    func control(_ type: String, _ value: Any) {
        guard playing != nil else { return }
        send(["op":"control","action":["type":type,"value":value]], scoped:true) { status in
            self.update(status)
            if type == "seek" {
                self.renderer?.redraw()
                self.systemPlayback.sync(self,force:true)
            }
        }
    }

    private func tick() {
        guard playing != nil, !polling, !timeline.scrubbing, !paused else { return }
        let token = generation
        polling = true
        Bridge.send(["op":"control","action":["type":"status"]]) { reply in
            self.polling = false
            guard token == self.generation else { return }
            if let status = reply["value"] as? Object { self.update(status) }
            else { self.message = reply.string("error"); self.paused = true; self.systemPlayback.sync(self) }
        }
    }

    private func update(_ status: Object) {
        guard !timeline.scrubbing else { return }
        timeline.position = max(0,min(duration,status.number("time")))
        if paused != status.flag("paused") { paused = status.flag("paused") }
        renderer?.paused = paused
        let display = Cue.display(cues, at:timeline.position)
        if lyric != display { lyric = display }
        let finished = status.flag("ended")
        if finished && !ended {
            ended = true
            paused = true
            advance(1)
        } else { ended = finished }
        systemPlayback.sync(self)
    }

    func taskState() {
        guard !fetchingTask else { return }
        fetchingTask = true
        Bridge.send(["op":"task"]) { reply in
            self.fetchingTask = false
            guard let result = reply["value"] as? Object else { self.message = reply.string("error"); return }
            let changed = self.task.number("revision") != result.number("revision")
            self.task = result
            if self.wasRunning && !result.flag("running") { self.message = result.string("detail") }
            self.wasRunning = result.flag("running")
            if changed, self.playing != nil, self.section != .vault {
                self.send(["op":"captions"], scoped:true) { document in
                    guard document["segments"] != nil else { return }
                    self.cues = Cue.read(document)
                    self.lyric = Cue.display(self.cues, at:self.timeline.position)
                }
            }
        }
    }

    func runTask(_ model: String? = nil) {
        guard section != .vault else { return }
        send(["op":model == nil ? "generate" : "install", "model":model ?? ""]) { _ in
            self.wasRunning = true
            self.taskState()
        }
    }

    func installEngine() {
        let panel = NSOpenPanel()
        panel.message = "选择与精简版同一次构建的 learning-engine 文件"
        if panel.runModal() == .OK, let url = panel.url {
            send(["op":"engine","path":url.path]) { _ in self.taskState() }
        }
    }

    func shutdown(_ completion: @escaping () -> Void) {
        timer?.invalidate()
        taskTimer?.invalidate()
        scanner.cancel()
        floating?.suspend(restore:false)
        floating = nil
        epoch = dao_revoke()
        if transferPrompt != nil { NSApp.abortModal() }
        reset()
        secrets = []
        Bridge.send(["op":"quit"]) { _ in completion() }
    }
}
