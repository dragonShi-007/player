import AppKit
import Combine

final class Timeline: ObservableObject {
    @Published private var clock = PlaybackClock()
    @Published var scrubbing = false
    var position: Double {
        get { clock.position }
        set { sample(newValue,rate:0) }
    }

    func sample(_ seconds:Double,rate:Double) {
        clock.sample(seconds,rate:rate,at:ProcessInfo.processInfo.systemUptime)
    }

    // Draw between the 5 Hz mpv polls without publishing frame-rate changes
    // to the whole window. Never extrapolate through a long stall.
    func estimate(paused:Bool) -> Double {
        if paused || scrubbing { return position }
        return clock.estimate(at:ProcessInfo.processInfo.systemUptime)
    }
}

@MainActor
final class Player: ObservableObject {
    let data = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        .appendingPathComponent("com.dao.bilingual-player", isDirectory: true)
    let desktop = DesktopServices()
    private(set) lazy var biometry = VaultBiometry(directory:data)
    @Published var modelTab = 0
    let canvas = NSView()
    let dock = NSView()
    @Published private(set) var camera: CameraRecorder?
    @Published private(set) var savingRecording: CameraRecorder?
    @Published private(set) var lastRecording = ""
    @Published var settingsPresented = false
    @Published var settingsPage = SettingsPage.playback
    @Published var options = PlaybackOptions.load() {
        didSet {
            options.save()
            if options.systemControls != oldValue.systemControls { systemPlayback.begin(self) }
            if options.countMusic != oldValue.countMusic { listening.reset(); playCounter = PlayCounter() }
            if options.musicOrder != oldValue.musicOrder, playing?.kind == "music" {
                configureOrder()
                systemPlayback.begin(self)
            }
            if options.musicOrder != oldValue.musicOrder || options.mix != oldValue.mix { planMusic() }
        }
    }
    @Published private(set) var mixing = false
    @Published private(set) var loudness = ""
    @Published private(set) var upcoming: Media?
    private(set) lazy var listening = ListeningJournal(directory:data)
    private var playCounter = PlayCounter()
    @Published private(set) var quality = SongQuality()
    private lazy var picksStore = PicksStore(directory:data)
    @Published private(set) var picks = MusicPicks() { didSet { groups.picksChanged() } }
    @Published var queueShown = false
    @Published var stageVisible = true
    @Published private(set) var queueRevision = 0
    private var priorityID: String?
    private var openingSong = false
    var musicFocus: Bool { fullscreen && (playing?.kind == "music" || openingSong) }
    var musicQueue: [Media] { playing?.kind == "music" ? playlist : [] }
    @Published var sleepDeadline: Date? { didSet { updateTaskTimer() } }
    @Published private(set) var speed = 1.0
    @Published private(set) var loopStart: Double?
    @Published private(set) var loopEnd: Double?
    @Published var adjustments = VideoAdjustments()
    @Published var captionDelay = 0.0 { didSet { syncCue() } }
    @Published private(set) var currentTrack = 0
    @Published private(set) var tracks = [Object]()
    @Published private(set) var chapters = [Object]()
    @Published private(set) var hardwareSurface = false
    @Published private(set) var diagnostics = Object()
    @Published private(set) var devices = [Object]()
    @Published private(set) var outputDevice = ""
    private var originalOrder = [Media]()
    private var lastVolume = 0.8
    private var checkingInfo = false
    @Published var picture = false
    @Published var fullscreen = false
    @Published var showTranscript = false
    @Published var controlsVisible = true
    @Published private(set) var captionChoices = [Object]()
    @Published private(set) var selectedCaption = 0
    @Published private(set) var partialTranslation = false
    @Published private(set) var cueRevision = 0
    @Published var recognition = RecognitionOptions.load() { didSet { recognition.save() } }
    @Published private(set) var previewing = false
    private var stream = ""
    private var cursor = 0
    private var hasSubtitles = false
    private var hideTask: DispatchWorkItem?
    var immersive:Bool { fullscreen && (playing?.kind == "video" || playing?.kind == "vault") && !picture }
    var acceptsVideoInput: Bool {
        guard !busy, !picture, !timeline.scrubbing, !editorPresented,
              !settingsPresented, camera == nil else { return false }
        return playing?.kind == "video" || (playing?.kind == "vault" && unlocked)
    }

    func revealControls(keep:Bool = false) {
        hideTask?.cancel()
        if !controlsVisible { controlsVisible = true }
        guard immersive, !keep else { return }
        let work = DispatchWorkItem { [weak self] in
            guard let self = self, self.immersive, !self.timeline.scrubbing else { return }
            self.controlsVisible = false
        }
        hideTask = work
        DispatchQueue.main.asyncAfter(deadline:.now()+2.6,execute:work)
    }
    @Published var editorPresented = false {
        didSet { if oldValue && !editorPresented { planMusic() } }
    }
    let videoListing = VideoListing()
    @Published var trash = [Media]() { didSet { videoListing.clear() } }
    @Published private(set) var cleanupDays = UserDefaults.standard.integer(forKey:"DaoWave.nativeTrashDays")
    private var cleanupCheck = Date.distantPast
    private(set) var libraryRoots = [String]()
    @Published var rootPath = ""
    @Published var edited = false
    private var playbackToken = ""
    private var sidecar = ""
    private var openImport: (id:String,generation:Int)?
    private var pollAgain = false
    private(set) var cues = [Cue]()
    @Published var section = SectionID.video
    @Published private(set) var libraryLayout = LibraryLayout.expanded
    var canToggleLibrary: Bool { LibraryLayout.matches(playing?.kind,in:section) }

    func toggleLibrary() {
        guard canToggleLibrary, !busy, !editorPresented, !settingsPresented else { return }
        queueShown = false
        showTranscript = false
        libraryLayout = libraryLayout == .compact ? .expanded : .compact
    }

    @Published var search = ""
    private(set) var videoVersion = 0
    @Published var videos = [Media]() { didSet { videoListing.clear(); videoVersion &+= 1 } }
    @Published private(set) var bookmarks = Set<Int>()
    let groups = MusicGroups()
    @Published var music = [Media]() { didSet { groups.clear() } }
    @Published var lists = [SongList]() { didSet { groups.clear() } }
    private let scanner = MusicScanner()
    private var scanID = 0
    @Published var secrets = [Media]()
    @Published var playing: Media?
    @Published var paused = true { didSet { if paused != oldValue { updatePlaybackTimer() } } }
    let timeline = Timeline()
    @Published var duration = 0.0
    @Published var volume = UserDefaults.standard.object(forKey: "volume") as? Double ?? 0.8

    weak var floating: FloatingPlayers?
    private let systemPlayback = SystemPlayback()
    @Published var lyricsVisible = false
    @Published var lyricsPassThrough = false { didSet { floating?.applyLyricsLock() } }
    @Published var cover: NSImage?
    private var coverTask: Task<Void,Never>?
    @Published var lyric: LyricDisplay?
    var line: String { lyric?.line ?? "" }
    @Published var detail = ""
    @Published var message = ""
    @Published var busy = false
    @Published var unlocked = false
    @Published var exists: Bool?
    @Published var task = Object() { didSet { updateTaskTimer() } }
    @Published var password = ""
    @Published var confirmation = ""
    private var epoch: UInt64 = 0
    @Published private(set) var protectingPlayback = false
    private(set) var displayPath = ""
    private let seekGate = LatestRequest()
    private var videoSeek: VideoSeek? {
        didSet { if (videoSeek == nil) != (oldValue == nil) { updatePlaybackTimer() } }
    }
    private var generation = 0
    private var openedAt = 0.0
    private var lastReport = 0.0
    private let report = CommandLine.arguments.contains("--playback-metrics")
    private var polling = false
    private var pausedSongPosition: Double?
    private var fetchingTask = false
    private var ended = false
    private(set) var renderer: FrameRenderer?
    private var stopping = false
    private var timer: Timer?
    private var taskTimer: Timer?
    private var playlist = [Media]() { didSet { cachedPlayingIndex = nil } }
    private var cachedPlayingIndex: Int?

    private func playingIndex(_ id:String) -> Int? {
        if let index = cachedPlayingIndex, playlist.indices.contains(index), playlist[index].id == id {
            return index
        }
        cachedPlayingIndex = playlist.firstIndex { $0.id == id }
        return cachedPlayingIndex
    }
    private weak var transferPrompt: NSAlert?

    var items: [Media] {
        let rows = section == .video ? videos : section == .music ? music : secrets
        return search.isEmpty ? rows : rows.filter { $0.title.localizedCaseInsensitiveContains(search) }
    }

    func attachCanvas(to host:NSView) {
        canvas.removeFromSuperview()
        canvas.frame = host.bounds
        canvas.autoresizingMask = [.width,.height]
        host.addSubview(canvas)
        renderer?.redraw()
    }

    func start(ready:@escaping () -> Void = {}) {
        busy = true
        loadRecords { self.busy = false }
        attachCanvas(to:dock)
        send(["op":"init", "data":data.path]) { _ in
            self.refresh(after:ready)
            self.taskState()
        }
    }

    // No periodic main-thread work at idle. A paused seek still needs status
    // polls until the new frame settles, even when the user never hits Play.
    private func updatePlaybackTimer() {
        guard !stopping, !paused || videoSeek != nil else {
            timer?.invalidate()
            timer = nil
            return
        }
        guard timer == nil else { return }
        // Keep the audio clock supplied during live resizing, menus and scroll tracking.
        let poll = Timer(timeInterval:0.20,repeats:true) { [weak self] _ in
            Task { @MainActor [weak self] in self?.tick() }
        }
        RunLoop.main.add(poll,forMode:.common)
        timer = poll
    }

    private func updateTaskTimer() {
        guard !stopping, task.flag("running") || sleepDeadline != nil else {
            taskTimer?.invalidate()
            taskTimer = nil
            return
        }
        guard taskTimer == nil else { return }
        taskTimer = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
            Task { @MainActor [weak self] in
                if self?.task.flag("running") == true { self?.taskState() }
                self?.checkSleep()
            }
        }
    }

    func send(_ request: Object, view: UInt = 0, scoped: Bool = false,
              completion: @escaping (Object) -> Void = { _ in }) {
        let token = generation
        let opening = request.string("op") == "open"
        let routed = opening && !request.string("device").isEmpty
        Bridge.send(request, view: view) { [weak self] reply in
            guard let self = self, !scoped || token == self.generation else { return }
            if let error = reply["error"] as? String {
                self.message = error
                if scoped { self.busy = false }
                if opening {
                    self.libraryLayout = .expanded
                    self.openingSong = false
                    self.queueShown = false
                    self.floating?.suspend()
                    self.floating?.closePicture()
                    if routed {
                        self.outputDevice = ""
                        self.message += "。下次打开将使用系统默认输出。"
                    }
                }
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
        if music.map({ $0.id }) != rows.map({ $0.id }) { music = rows.map { picks.decorated($0,in:data) } }
        guard section == .music else { return }
        scanID += 1
        let token = scanID
        scanner.scan(rows,directory:data.appendingPathComponent("music")) { [weak self] tracks in
            guard let self = self, self.scanID == token else { return }
            self.music = tracks.map { self.picks.decorated($0,in:self.data) }
            if let current = self.playing, current.kind == "music",
               let tagged = self.music.first(where:{ $0.id == current.id }),
               tagged.title != current.title || tagged.album != current.album || tagged.artist != current.artist {
                self.playing = tagged
                self.detail = tagged.artist
                self.systemPlayback.metadata(self)
            }
        }
    }

    func refreshMusic() {
        changeList("list")
        Bridge.fetchLibrary("musicLibrary") { result,error in
            if let rows = result?.music { self.readMusic(rows) }
            else if let error = error { self.message = error }
        }
    }

    func refresh(force:Bool = false, after:@escaping () -> Void = {}) {
        // Only load the music index when a music view needs it. In particular
        // a video import or startup should not traverse a large song library.
        if section == .music { changeList("list") }
        Bridge.fetchLibrary(section == .music ? "library" : "videoLibrary",force:force) { result,error in
            guard let result = result else { self.message = error ?? "读取视频库失败"; return }
            self.libraryRoots = result.roots
            self.rootPath = result.destination
            self.trash = result.trash
            self.videos = result.videos
            if let rows = result.music { self.readMusic(rows) }
            after()
            self.cleanTrashIfDue()
        }
        if unlocked {
            send(["op":"vault"], scoped:true) { self.setPrivateRows($0) }
        }
    }

    func setCleanup(_ days:Int) {
        guard [0,7,30,90].contains(days) else { return }
        cleanupDays = days
        UserDefaults.standard.set(days,forKey:"DaoWave.nativeTrashDays")
        cleanupCheck = .distantPast
        cleanTrashIfDue()
    }

    // Check on launch and on library refresh. Recheck identity and age in
    // Rust for every item, including if a restore raced this snapshot.
    private func cleanTrashIfDue() {
        let days = cleanupDays
        guard [7,30,90].contains(days), Date() >= cleanupCheck, section == .video else { return }
        cleanupCheck = Date().addingTimeInterval(86400)
        let cutoff = (Date().timeIntervalSince1970 - Double(days)*86400)*1000
        let expired = trash.filter { !$0.row.flag("missing") && $0.row.number("deletedAt") <= cutoff }
        func removeNext(_ index:Int) {
            guard index < expired.count, cleanupDays == days, section == .video else { return }
            let item = expired[index]
            let request: Object = ["op":"changeVideo","id":item.id,"signature":item.row.string("fileSignature"),
                                   "change":["action":"purge","days":days] as Object]
            Bridge.send(request) { reply in
                if reply["error"] == nil { self.trash.removeAll { $0.id == item.id } }
                else if self.section == .video { self.message = "部分回收站项目未能自动清理，请刷新后检查。" }
                removeNext(index+1)
            }
        }
        removeNext(0)
    }

    private func setPrivateRows(_ result: Object) {
        secrets = result.rows("items").map { Media(kind:"vault", row:$0) }
        if result.number("damaged") > 0 { message = "部分加密项目无法读取，请检查存储设备。" }
    }

    func select(_ next: SectionID) {
        guard camera == nil, !editorPresented else { return }
        queueShown = false
        showTranscript = false
        libraryLayout = .expanded
        guard section != next else { return }
        openImport = nil
        if section == .vault { lock(refresh:false) }
        if section == .music { scanID += 1; scanner.cancel() }
        section = next
        search = ""
        message = ""
        if next == .vault {
            PosterCache.shared.clear()
            desktop.cancelNotice()
            outputDevice = ""
            reset()
            send(["op":"stop"])
            checkVault(onEntry:true)
        } else if next == .ai { taskState() }
        else if next == .music { refreshMusic() }
        else { refresh() }
    }

    // Only this one-shot, generation-scoped reply may start automatic
    // authentication. Lock, app activation and SwiftUI redraws must not.
    private func checkVault(onEntry:Bool = false) {
        exists = nil
        send(["op":"vaultInfo"], scoped:true) { result in
            guard self.section == .vault else { return }
            self.exists = result.flag("exists")
            self.biometry.prepare(result.string("binding"))
            if onEntry && self.password.isEmpty && self.biometry.canUnlock { self.touchUnlock() }
        }
    }

    func unlock() {
        guard let exists = exists, section == .vault, !busy, !unlocked, !biometry.authenticating else { return }
        if !exists && password != confirmation { message = "两次输入的密码不一致"; return }
        let enroll = exists && biometry.enroll
        submitPassword(password,setup:!exists,enroll:enroll)
    }

    func touchUnlock() {
        guard exists == true, section == .vault, !busy, !unlocked, NSApp.isActive,
              dock.window?.isVisible == true, !settingsPresented, biometry.canUnlock else { return }
        let token = epoch
        busy = true
        password = ""
        confirmation = ""
        biometry.read { [weak self] secret, failure in
            guard let self = self, self.section == .vault, self.epoch == token, !self.unlocked else { return }
            guard let secret = secret, NSApp.isActive, self.dock.window?.isVisible == true else {
                self.busy = false
                self.message = failure ?? "Touch ID 未完成验证，请重试或使用密码。"
                return
            }
            self.submitPassword(secret,setup:false,enroll:false)
        }
    }

    private func submitPassword(_ secret:String,setup:Bool,enroll:Bool) {
        let binding = biometry.binding
        let enrollment = enroll ? secret : nil
        var request:Object = ["op":"unlock","epoch":epoch,"password":secret,"setup":setup]
        if !setup { request["binding"] = binding }
        busy = true
        message = ""
        password = ""
        confirmation = ""
        biometry.enroll = false
        send(request,scoped:true) { result in
            guard self.section == .vault, NSApp.isActive else { self.lock(); return }
            self.busy = false
            self.unlocked = true
            self.exists = true
            self.setPrivateRows(result)
            if let enrollment = enrollment { self.biometry.save(enrollment,for:binding,player:self) }
        }
    }

    func lock(refresh:Bool = true) {
        guard section == .vault else { return }
        biometry.cancel()
        epoch = dao_revoke()
        if transferPrompt != nil { NSApp.abortModal() }
        reset()
        password = ""
        confirmation = ""
        search = ""
        secrets = []
        unlocked = false
        send(["op":"lock"])
        if refresh { checkVault() }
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
            self.taskState()
            self.refresh()
        }
    }

    func openCamera() {
        guard section == .video, !busy, !editorPresented, !settingsPresented,
              camera == nil, savingRecording == nil else { return }
        // Save playback position and stop the speakers before opening the mic.
        openImport = nil
        if playing != nil { stopPlayback() }
        showTranscript = false
        message = ""
        let previousSearch = search
        let recorder = CameraRecorder(onSaving:{ [weak self] recorder in
            self?.savingRecording = recorder
            self?.camera = nil
        }) { [weak self] row, warning in
            guard let self = self else { return }
            self.savingRecording = nil
            self.camera = nil
            guard self.section == .video else { return }
            guard let row = row else {
                if !warning.isEmpty { self.message = warning }
                return
            }
            if self.search == previousSearch { self.search = "" }
            self.lastRecording = row.string("id")
            self.message = warning.isEmpty ? "录像已保存到视频库 · " + row.string("name") : "录像已入库 · " + warning
            self.refresh()
        }
        camera = recorder
        recorder.open()
    }

    func pick(musicOnly: Bool) {
        guard camera == nil, !busy, !editorPresented, !settingsPresented else { return }
        select(musicOnly ? .music : .video)
        let panel = NSOpenPanel()
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = true
        panel.allowedFileTypes = musicOnly ? FinderMedia.audioExtensions : VideoFiles.extensions
        panel.prompt = musicOnly ? "添加音乐" : "移入视频库"
        panel.message = musicOnly ? "保留原文件，仅记录文件位置。" : "成功解码后会将原文件移动到视频库。"
        guard panel.runModal() == .OK, !panel.urls.isEmpty else { return }
        if musicOnly {
            linkMusic(panel.urls,playFirst:false)
        } else {
            importVideos(panel.urls, autoplay:panel.urls.count == 1)
        }
    }

    func linkMusic(_ files:[URL],playFirst:Bool) {
        let version = generation
        send(["op":"linkBatch","files":files.map { $0.path }]) { result in
            self.refreshMusic()
            let queue = result.rows("tracks").map { Media(kind:"music",row:$0) }
            guard playFirst, self.generation == version, self.section == .music, !self.settingsPresented,
                  let first = queue.first else { return }
            self.play(first,queue:queue)
        }
    }

    func stopPlayback() {
        guard !busy, !editorPresented else { return }
        reset()
        send(["op":"stop"]) { _ in self.refresh() }
    }

    private func reset(continuingMusic:Bool = false, keepingPicture:Bool = false,
                       layout:LibraryLayout = .expanded) {
        libraryLayout = layout
        if !keepingPicture || renderer?.picture != nil { floating?.closePicture() }
        listening.reset()
        loopStart = nil
        loopEnd = nil
        tracks = []
        chapters = []
        diagnostics = [:]
        devices = []
        adjustments = VideoAdjustments()
        currentTrack = 0
        hardwareSurface = false
        originalOrder = []
        priorityID = nil
        queueRevision &+= 1
        openingSong = continuingMusic
        if !continuingMusic { queueShown = false }
        upcoming = nil
        mixing = false
        loudness = ""
        playbackToken = ""
        sidecar = ""
        edited = false
        editorPresented = false
        systemPlayback.clear()
        if !continuingMusic { floating?.suspend() }
        coverTask?.cancel()
        coverTask = nil
        cover = nil
        seekGate.invalidate()
        videoSeek = nil
        protectingPlayback = false
        displayPath = ""
        generation += 1
        renderer?.stop()
        renderer = nil
        canvas.subviews.forEach { $0.isHidden = true }
        cues = []
        bookmarks.removeAll()
        captionChoices = []
        selectedCaption = 0
        hasSubtitles = false
        partialTranslation = false
        previewing = false
        stream = ""
        cursor = 0
        showTranscript = false
        hideTask?.cancel()
        controlsVisible = true
        captionDelay = 0
        playlist = []
        playing = nil
        timeline.position = 0
        duration = 0
        paused = true
        ended = false
        timeline.scrubbing = false
        pausedSongPosition = nil
        busy = false
        detail = ""
        lyric = nil
        message = ""
    }

    func play(_ item: Media, queue: [Media]? = nil, continuing:Bool = false, compatibility:Bool = false, startAt:Double? = nil) {
        guard camera == nil, !busy, !editorPresented, (item.kind == "vault") == (section == .vault) else { return }
        let sequence = queue ?? items.filter { !$0.row.flag("missing") }
        let baseOrder = continuing ? originalOrder : sequence
        reset(continuingMusic:item.kind == "music",keepingPicture:item.kind == "video",
              layout:libraryLayout.opening(item.kind,in:section,continuing:continuing))
        busy = true
        playlist = sequence
        originalOrder = baseOrder.isEmpty ? sequence : baseOrder
        let rate = item.kind == "music" ? 1.0 : options.videoSpeed
        var id: UInt = 0
        if item.kind != "music" {
            let surface = NSView(frame:canvas.bounds)
            surface.autoresizingMask = [.width,.height]
            canvas.addSubview(surface)
            id = UInt(bitPattern:Unmanaged.passRetained(surface).toOpaque())
        }
        var request: Object = ["op":"open","kind":item.kind,"path":item.row.string("path"),"id":item.id,
                               "volume":volume,"speed":rate]
        if item.isPublic { request["device"] = outputDevice }
        if item.kind == "video" {
            openedAt = ProcessInfo.processInfo.systemUptime
            if let startAt = startAt { request["startAt"] = startAt }
            request["sampleBuffers"] = desktop.systemPicture
            request["metal"] = !compatibility && options.display != .compatible
            let screen = canvas.window?.screen ?? NSScreen.main
            request["edr"] = options.display == .edr && (screen?.maximumPotentialExtendedDynamicRangeColorComponentValue ?? 1) > 1
        }
        if item.kind == "music", tone(item).enabled, tone(item) != Equalizer() {
            request["equalizer"] = tone(item).request
        }
        send(request,view:id,scoped:true) { info in
            self.openingSong = false
            self.speed = rate
            self.tracks = info.rows("tracks")
            self.currentTrack = Int(info.number("track"))
            self.chapters = info.rows("chapters")
            let metal = info.string("output") == "metal"
            self.hardwareSurface = info.string("output") == "cocoa" || metal
            self.displayPath = metal ? (info.flag("edr") ? "Metal · PQ / EDR" : "Metal · SDR")
                : (self.hardwareSurface ? "Cocoa · SDR" : "内存渲染 · SDR")
            if item.kind == "video" && !metal && self.options.display != .compatible { self.message = "已回退到兼容输出" }
            if item.kind == "video" && self.report {
                print("DaoWave  打开至解码就绪(ms)",Int((ProcessInfo.processInfo.systemUptime-self.openedAt)*1000),self.displayPath,info.string("decoder"))
            }
            if !info.string("warning").isEmpty { self.message = info.string("warning") }
            self.busy = false
            self.duration = info.number("duration")
            if info.string("output") == "canvas" || metal {
                let version = self.generation
                self.renderer = FrameRenderer(canvas:self.canvas, width:info.number("width"), height:info.number("height"),
                                              metal:metal,hdr:info.flag("edr"),fps:info.number("fps")) { [weak self] in
                    guard let self = self, self.generation == version, self.playing?.kind == "video" else { return }
                    self.floating?.closePicture()
                    self.play(item,queue:self.playlist,continuing:true,compatibility:true)
                }
                self.renderer?.playbackRate = rate
            }
            if let row = info["item"] as? Object {
                self.playing = Media(kind:"video", row:row)
                if !row.string("notice").isEmpty { self.message = row.string("notice") }
            } else { self.playing = item }
            if item.kind == "music" {
                self.loadSong(item,info:info)
            }
            else {
                let size = "\(Int(info.number("width"))) × \(Int(info.number("height")))"
                let output = info.string("decoder")
                self.detail = [size, info.string("codec"), output].filter { !$0.isEmpty }.joined(separator:"   ·   ")
            }
            let lyrics = info["lyrics"] as? Object
            self.sidecar = lyrics?.string("content") ?? ""
            self.playbackToken = info.string("token")
            self.hasSubtitles = info.flag("hasSubtitles")
            self.applyCues(info["captions"] as? Object ?? [:])
            self.update(info["status"] as? Object ?? [:])
            if item.kind == "music" {
                if !continuing { self.configureOrder() }
                self.planMusic()
            }
            self.systemPlayback.begin(self)
            self.scanSubtitles()
            if self.task.flag("running") && item.isPublic { self.refreshCues() }
            self.revealControls()
        }
    }

    private func scanSubtitles() {
        guard playing?.kind == "video", hasSubtitles else { return }
        send(recognition.request("scan",token:playbackToken,song:false),scoped:true) { _ in self.taskState() }
    }

    func chooseCaption(_ value:Int) {
        guard playing?.kind == "video", !edited else { return }
        var request = recognition.request("choose",token:playbackToken,song:false)
        request["choice"] = value
        send(request,scoped:true) { _ in self.taskState() }
    }

    func retryTranslation(_ index:Int? = nil) {
        guard playing?.isPublic == true, !previewing else { return }
        var request = recognition.request("retry",token:playbackToken,song:playing?.kind == "music")
        if let index = index { request["segment"] = index }
        send(request,scoped:true) { self.submitted($0) }
    }

    private func loadSong(_ item: Media,info:Object) {
        let current = picks.decorated(music.first { $0.id == item.id } ?? item,in:data)
        playing = current
        playCounter = PlayCounter()
        captionDelay = picks.profile(item.id).delay ?? 0
        quality = SongQuality()
        let path = current.id, length = duration, token = playbackToken
        DispatchQueue.global(qos:.utility).async {
            let result = SongQuality.read(path:path,duration:length)
            DispatchQueue.main.async {
                if self.playbackToken == token { self.quality = result; self.readDiagnostics() }
            }
        }
        if options.countMusic && picks.recent.first != current.id && !picksStore.readFailed {
            picks.heard(current)
            savePicks()
        }
        detail = current.artist.isEmpty && picks.profile(item.id).tags == nil ? info.string("artist") : current.artist
        floating?.syncLyrics()
        loadArtwork(current)
    }

    private func loadArtwork(_ item:Media) {
        coverTask?.cancel()
        cover = nil
        coverTask = Task { [weak self] in
            guard let image = await Artwork.load(path:item.id,custom:item.row.string("customArt")), !Task.isCancelled,
                  let self = self, self.playing?.id == item.id else { return }
            self.cover = NSImage(cgImage:image,size:.zero)
            self.systemPlayback.metadata(self)
        }
    }

    private func planMusic() {
        guard playing?.kind == "music", !playbackToken.isEmpty else { return }
        upcoming = nextIndex(1,automatic:true).map { playlist[$0] }
        var plan = options.mix.plan(token:playbackToken,next:upcoming?.id,
                                    suspended:editorPresented || loopStart != nil)
        if let next = upcoming, plan["next"] != nil { plan["nextEqualizer"] = tone(next).request }
        send(plan,scoped:true)
    }

    func beginEditing() {
        guard playing?.isPublic == true, !busy else { return }
        floating?.closePicture()
        guard playing?.kind == "music" else { editorPresented = true; return }
        // Keep the audio source fixed for the lifetime of a lyric draft.
        let plan = options.mix.plan(token:playbackToken,next:nil,suspended:true)
        send(plan,scoped:true) { _ in self.editorPresented = true }
    }

    // mpv is already playing the new song. Never reopen it or reset its clock.
    private func handoff(_ info:Object) {
        let path = info.string("path")
        guard playing?.kind == "music", section != .vault, !path.isEmpty else { return }
        // An edit can arrive after mpv has already crossed the gapless
        // boundary. Adopt the authoritative track and token even if removed.
        let song = playlist.first { $0.id == path } ?? music.first { $0.id == path }
            ?? Media(kind:"music",row:["path":path,"name":URL(fileURLWithPath:path).lastPathComponent])
        if !playlist.contains(where:{ $0.id == path }) {
            let index = playlist.firstIndex(where:{ $0.id == playing?.id }).map { $0+1 } ?? 0
            playlist.insert(song,at:index)
            originalOrder = playlist
        }
        priorityID = nil
        queueRevision &+= 1
        generation += 1
        listening.reset()
        playbackToken = info.string("token")
        ended = false
        timeline.scrubbing = false
        pausedSongPosition = nil
        timeline.position = 0
        duration = info.number("duration")
        speed = 1
        loopStart = nil
        loopEnd = nil
        captionDelay = 0
        diagnostics = [:]
        sidecar = (info["lyrics"] as? Object)?.string("content") ?? ""
        applyCues(info["captions"] as? Object ?? [:])
        loadSong(song,info:info)
        if task.flag("running") { refreshCues() }
        systemPlayback.begin(self)
        planMusic()
    }

    private func updateMix(_ status:Object) {
        if let song = status["handoff"] as? Object { handoff(song) }
        if mixing != status.flag("mixing") { mixing = status.flag("mixing") }
        let label: String
        switch status.string("analysis") {
        case "analyzing": label = "分析响度中"
        case "unavailable": label = "分析失败 · 原始响度"
        case "ready": label = String(format:"响度修正 %+.1f dB",status.number("gain"))
        default: label = ""
        }
        if loudness != label { loudness = label }
        if !status.string("warning").isEmpty { message = status.string("warning") }
    }

    private func configureOrder() {
        guard let item = playing, item.kind == "music" else { return }
        priorityID = nil
        queueRevision &+= 1
        playlist = options.musicOrder == .shuffled
            ? [item] + originalOrder.filter { $0.id != item.id }.shuffled() : originalOrder
    }

    private func nextIndex(_ delta:Int,automatic:Bool) -> Int? {
        guard let item = playing, let i = playingIndex(item.id) else { return nil }
        if item.kind == "music" {
            if delta == 1, let id = priorityID, let target = playlist.firstIndex(where:{ $0.id == id }) {
                return target
            }
            return options.musicOrder.nextIndex(current:i,count:playlist.count,delta:delta,automatic:automatic)
        }
        guard playlist.indices.contains(i+delta) else { return nil }
        if automatic && !options.videoOrder.permits(item,playlist[i+delta]) { return nil }
        return i+delta
    }

    func toggleQueue() {
        guard playing?.kind == "music", !editorPresented else { return }
        showTranscript = false
        queueShown.toggle()
    }

    func playQueued(_ song:Media) {
        guard playing?.kind == "music", playlist.contains(where:{ $0.id == song.id }) else { return }
        play(song,queue:playlist,continuing:true)
    }

    func editQueue(_ edit:QueueEdit) {
        guard !busy, !editorPresented, let item = playing, item.kind == "music",
              let rows = edit.apply(to:playlist,current:item.id) else { return }
        playlist = rows
        originalOrder = rows
        if case let .next(track) = edit { priorityID = track.id }
        else if let i = rows.firstIndex(where:{ $0.id == item.id }),
                i+1 >= rows.count || rows[i+1].id != priorityID { priorityID = nil }
        queueRevision &+= 1
        planMusic()
        systemPlayback.begin(self)
    }

    func changeSongFile(_ item:Media,action:String,file:String = "",files:[String] = []) {
        guard !busy, item.kind == "music", !editorPresented else { return }
        guard !picksStore.readFailed else { message = "请先修复无法读取的音乐记录。"; return }
        busy = true
        scanID += 1
        scanner.cancel()
        Bridge.send(["op":"songFile","action":action,"path":item.id,"file":file,"files":files]) { response in
            self.busy = false
            if let error = response["error"] as? String {
                self.message = error
                self.refreshMusic()
                return
            }
            guard let result = response["value"] as? Object else { return }
            let target = (result["track"] as? Object).map { Media(kind:"music",row:$0) }
            let oldArt = self.picks.profile(item.id).cover
            self.picks.remap(item.id,to:target?.id)
            self.savePicks(discard:oldArt.map { [$0] } ?? [])
            let replacement = target.map { self.picks.decorated($0,in:self.data) }
            func update(_ rows:[Media]) -> [Media] {
                rows.compactMap { row in
                    guard row.kind == "music", row.id == item.id else { return row }
                    return replacement
                }
            }
            self.playlist = update(self.playlist)
            self.originalOrder = update(self.originalOrder)
            if self.priorityID == item.id { self.priorityID = target?.id }
            self.music = update(self.music)
            self.queueRevision &+= 1
            self.planMusic()
            self.message = result.string("warning")
            self.refreshMusic()
        }
    }

    func saveTags(_ item: Media, tags:SongTags?, artwork:UUID?, album:Bool) {
        guard item.kind == "music", !picksStore.readFailed, tags?.valid != false,
              music.contains(where:{ $0.id == item.id }) else {
            message = "曲库记录不可用，无法保存歌曲信息。"
            return
        }
        var changed = Set([item.id])
        if album && !item.album.isEmpty {
            let groups = MusicGroup.groups(music,view:.albums,lists:[])
            if let group = groups.first(where:{ $0.tracks.contains(where:{ $0.id == item.id }) }) {
                changed.formUnion(group.tracks.map(\.id))
            }
        }
        var discarded = Set<UUID>()
        var updated = picks
        for id in changed {
            if let old = updated.profile(id).cover { discarded.insert(old) }
            updated.edit(id) {
                if id == item.id { $0.tags = tags }
                $0.cover = artwork
            }
        }
        picks = updated
        savePicks(discard:discarded)
        func decorate(_ row:Media) -> Media {
            guard changed.contains(row.id) else { return row }
            return picks.profile(row.id).apply(row,in:data)
        }
        music = music.map(decorate)
        playlist = playlist.map(decorate)
        originalOrder = originalOrder.map(decorate)
        upcoming = upcoming.map(decorate)
        if let song = playing, song.kind == "music", changed.contains(song.id) {
            let new = decorate(song)
            playing = new
            detail = new.artist
            loadArtwork(new)
            systemPlayback.metadata(self)
        }
        // A reset needs the unmodified file tags from the scanner.
        if tags == nil { refreshMusic() }
    }

    func adjustCaptionDelay(_ value:Double) {
        guard (-10...10).contains(value) else { return }
        captionDelay = value
        guard let song = playing, song.kind == "music" else { return }
        picks.edit(song.id) { $0.delay = value == 0 ? nil : value }
        savePicks()
    }

    func tone(_ song:Media) -> Equalizer { picks.profile(song.id).equalizer ?? options.equalizer }
    var songTone: Bool {
        guard let song = playing, song.kind == "music" else { return false }
        return picks.profile(song.id).equalizer != nil
    }

    func favorite(_ song:Media) {
        guard !picksStore.readFailed else { message = "收藏记录无法读取，已暂停写入。"; return }
        picks.toggle(song)
        savePicks()
    }

    func clearListening() {
        listening.clear()
        playCounter = PlayCounter()
        picks.clearHistory()
        savePicks()
    }

    private func savePicks(discard:Set<UUID> = []) {
        picksStore.save(picks,discard:discard) { [weak self] in self?.message = "音乐记录保存失败，请检查磁盘空间和权限。" }
    }

    func canAdvance(_ delta:Int) -> Bool { nextIndex(delta,automatic:false) != nil }

    func advance(_ delta:Int,automatic:Bool = false) {
        guard !editorPresented, let index = nextIndex(delta,automatic:automatic) else { return }
        play(playlist[index],queue:playlist,continuing:true)
    }

    func control(_ type: String, _ value: Any) {
        guard playing != nil else { return }
        if type == "seek" || type == "speed" { listening.reset() }
        if type == "seek", let seconds = value as? Double, playing?.kind != "music" {
            guard seconds.isFinite else { return }
            let target = min(duration,max(0,seconds))
            let gate = seekGate, ticket = gate.issue(), token = playbackToken
            videoSeek = VideoSeek(target)
            timeline.position = target
            syncCue()
            Bridge.worker.async { [weak self] in
                guard gate.current(ticket) else { return }
                let result = Bridge.call(["op":"control","token":token,"action":["type":"seek","value":target]])
                DispatchQueue.main.async { [weak self] in
                    guard let self = self, gate.current(ticket), self.playbackToken == token else { return }
                    if let status = result["value"] as? Object {
                        self.update(status)
                        self.videoSeek?.submitted()
                        self.systemPlayback.sync(self,force:true)
                    } else {
                        self.videoSeek = nil
                        self.message = result.string("error")
                    }
                }
            }
            return
        }
        send(["op":"control","token":playbackToken,"action":["type":type,"value":value]], scoped:true) { status in
            if type == "speed", let rate = value as? Double {
                self.speed = rate
                self.renderer?.playbackRate = rate
                self.systemPlayback.sync(self,force:true)
            }
            // A paused audio output may keep reporting its old buffered PTS
            // until it resumes. Honor a successful exact seek through subsequent
            // volume/speed changes, then return to the audio clock on resume.
            if type == "seek", self.playing?.kind == "music", status.flag("paused") {
                self.pausedSongPosition = value as? Double
            }
            self.update(status)
            if type == "seek" {
                self.renderer?.redraw()
                self.systemPlayback.sync(self,force:true)
            }
        }
    }

    private func tick() {
        guard playing != nil, !polling, !timeline.scrubbing, !paused || videoSeek != nil else { return }
        let token = generation
        polling = true
        Bridge.send(["op":"control","action":["type":"status"]]) { reply in
            self.polling = false
            guard token == self.generation else { return }
            if let status = reply["value"] as? Object { self.update(status) }
            else {
                self.videoSeek = nil
                self.message = reply.string("error")
                self.paused = true
                self.systemPlayback.sync(self)
            }
        }
    }

    private func update(_ status: Object) {
        if protectingPlayback != status.flag("protecting") { protectingPlayback = status.flag("protecting") }
        if report, playing?.kind == "video" {
            let now = ProcessInfo.processInfo.systemUptime
            if now-lastReport >= 1 {
                lastReport = now
                print("DaoWave  秒",Int(now-openedAt),"累计掉帧",Int(status.number("dropped")),"AI 限速",protectingPlayback)
            }
        }
        if playing?.kind == "music" { updateMix(status) }
        guard !timeline.scrubbing else { return }
        if !status.flag("paused") || status.flag("ended") { pausedSongPosition = nil }
        let seekingVideo = videoSeek != nil
        if videoSeek?.settled(status) == true { videoSeek = nil }
        let seconds = max(0,min(duration,videoSeek?.target ?? pausedSongPosition ?? status.number("time")))
        timeline.sample(seconds,rate:status.flag("paused") || seekingVideo || status.flag("seeking") ? 0 : speed)
        if paused != status.flag("paused") { paused = status.flag("paused") }
        if renderer?.paused != paused { renderer?.paused = paused }
        syncCue()
        if seekingVideo && paused { renderer?.redraw() }
        if options.countMusic, let song = playing, song.kind == "music" {
            let seconds = listening.update(song,artist:detail,playing:!paused && !status.flag("ended"),
                                           position:timeline.position,speed:speed)
            if !picksStore.readFailed && playCounter.record(seconds:seconds,duration:duration) {
                picks.edit(song.id) { $0.plays = min(1_000_000_000,($0.plays ?? 0)+1) }
                savePicks()
            }
        }
        let finished = videoSeek == nil && status.flag("ended")
        if finished && !ended {
            ended = true
            paused = true
            systemPlayback.sync(self,force:true)
            advance(1,automatic:true)
            return
        } else { ended = finished }
        systemPlayback.sync(self)
    }

    private func refreshCues() {
        let token = playbackToken
        let request:Object = ["op":"captions","token":token,"stream":stream,"cursor":cursor]
        Bridge.send(request) { result in
            guard self.playbackToken == token, self.playing?.isPublic == true,
                  let patch = result["value"] as? Object else { return }
            guard !patch.string("stream").isEmpty else { self.applyCues(patch); return }
            let translating = patch.flag("translating")
            if patch.flag("reset") {
                if let base = patch["base"] as? Object { self.applyCues(base) }
                else { self.cues = []; self.partialTranslation = false }
            }
            self.stream = patch.string("stream")
            self.cursor = Int(patch.number("cursor"))
            self.previewing = !translating
            let changes = patch.rows("changes")
            Cue.apply(changes,translating:translating,to:&self.cues)
            self.cueRevision &+= 1
            self.syncCue()
        }
    }

    private func applyCues(_ document:Object) {
        stream = ""
        cursor = 0
        previewing = false
        bookmarks = Set(document["bookmarks"] as? [Int] ?? [])
        edited = document.flag("edited")
        captionChoices = document.rows("choices")
        selectedCaption = Int(document.number("selected"))
        partialTranslation = document.flag("partial")
        cues = Cue.read(document,lyrics:sidecar)
        cueRevision &+= 1
        syncCue()
    }

    private func syncCue() {
        let display = Cue.display(cues,at:timeline.position - captionDelay)
        if lyric != display { lyric = display }
    }

    func saveCues(_ rows:[Cue]?, done:@escaping (String?) -> Void) {
        guard playing?.isPublic == true, editorPresented else { done("此媒体无法编辑"); return }
        let token = playbackToken
        let req: Object = ["op":rows == nil ? "resetCues" : "saveCues", "token":token,
                           "segments":(rows ?? []).map { $0.document }]
        Bridge.send(req) { reply in
            guard token == self.playbackToken else { done("播放内容已切换"); return }
            if let error = reply["error"] as? String { done(error); return }
            self.applyCues(reply["value"] as? Object ?? [:])
            done(nil)
        }
    }

    func queueAction(_ action:String,id:String = "") {
        send(["op":"queue","action":action,"id":id]) { _ in self.taskState() }
    }

    func taskState() {
        if fetchingTask { pollAgain = true; return }
        fetchingTask = true
        Bridge.send(["op":"task"]) { reply in
            self.fetchingTask = false
            defer {
                if self.pollAgain { self.pollAgain = false; self.taskState() }
            }
            guard let result = reply["value"] as? Object else { self.message = reply.string("error"); return }
            let old = self.task
            self.task = result
            let finished = result.rows("finished").filter { $0.number("serial") > old.number("serial") }
            if let newest = finished.first, self.section != .vault {
                self.message = newest.string("title") + " · " + newest.string("detail")
            }
            self.desktop.finished(from:old,to:result)
            if !result.string("detail").isEmpty { self.message = result.string("detail") }
            let open = self.openImport
            let match = finished.first { $0.string("id") == open?.id }
            if match != nil { self.openImport = nil }
            if result.number("library") != old.number("library") {
                self.refresh {
                    guard let match = match, open?.generation == self.generation,
                          self.section == .video, !self.busy, !self.editorPresented else { return }
                    let available = self.videos.filter { !$0.row.flag("missing") }
                    if let item = available.first(where: { $0.id == match.string("video") }) {
                        self.play(item,queue:available)
                        self.message = match.string("detail")
                    }
                }
            }
            if result.number("revision") != old.number("revision"), self.playing?.isPublic == true {
                self.refreshCues()
            }
        }
    }

    func importVideos(_ urls:[URL],autoplay:Bool = false) {
        guard section == .video, !urls.isEmpty else { return }
        let version = generation
        send(["op":"imports","files":urls.map { $0.path }]) { result in
            if autoplay, version == self.generation, self.section == .video {
                self.openImport = (result.string("id"),version)
            }
            self.submitted(result)
        }
    }

    private func submitted(_ result:Object) {
        if section != .vault { message = "已加入 \(Int(result.number("count"))) 项后台任务，可在「本地 AI」查看进度。" }
        taskState()
    }

    func runTask(_ model:String? = nil, offline:String? = nil) {
        guard section != .vault else { return }
        if model == nil && edited {
            message = "校对稿优先显示，请先在编辑器中还原原稿再重新识别。"
            return
        }
        var request = recognition.request(model == nil ? "generate" : "install",
                                          token:playbackToken,song:playing?.kind == "music")
        if let model = model { request["model"] = model }
        if let offline = offline { request["offline"] = offline }
        send(request) { result in
            if model == nil && self.playing?.kind == "video" && self.section == .video {
                self.showTranscript = true
            }
            self.submitted(result)
        }
    }

    func manageModel(_ request:Object) {
        guard section != .vault else { return }
        send(request) { _ in
            if request.string("model") == "vocals" { self.recognition.vocals = false }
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

    func prepareMaintenance(cleaning:Bool = false,_ ready:@escaping () -> Void) {
        busy = true
        // Only cleanup needs exclusive access to the disposable tags file.
        // Other operations can leave an in-progress music scan running.
        if cleaning {
            scanID += 1
            scanner.drain(ready)
        } else {
            listening.drain { self.picksStore.drain(ready) }
        }
    }

    func reloadRecords(_ done:@escaping () -> Void) {
        loadRecords {
            self.lists = []
            self.refresh(force:true)
            done()
        }
    }

    private func loadRecords(_ done:@escaping () -> Void) {
        let url = data
        Bridge.worker.async {
            let journal = ListeningJournal(directory:url)
            let store = PicksStore(directory:url)
            let saved = store.load()
            DispatchQueue.main.async {
                self.listening = journal
                journal.onError = { [weak self] detail in self?.message = detail }
                self.picksStore = store
                self.picks = saved
                if store.readFailed { self.message = "收藏与最近播放记录无法读取，已暂停写入以保护原有数据。" }
                if journal.readFailed { self.message = "听歌统计文件无法读取，已暂停记录以保护原有数据。" }
                done()
            }
        }
    }

    func shutdown(_ completion: @escaping () -> Void) {
        if let camera = camera ?? savingRecording {
            camera.finishAndClose(onQuit:{ self.shutdown(completion) })
            return
        }
        stopping = true
        desktop.stop()
        timer?.invalidate()
        taskTimer?.invalidate()
        scanner.cancel()
        floating?.closePicture()
        floating?.suspend(restore:false)
        floating = nil
        biometry.cancel()
        epoch = dao_revoke()
        if transferPrompt != nil { NSApp.abortModal() }
        reset()
        secrets = []
        listening.finish()
        picksStore.finish()
        Bridge.send(["op":"quit"]) { _ in completion() }
    }
}

extension Player {
    func showSettings(_ page:SettingsPage = .playback) {
        guard camera == nil, !editorPresented, !settingsPresented, !busy else { return }
        if section == .vault { lock() }
        openImport = nil
        floating?.returnToMain()
        settingsPage = page
        settingsPresented = true
    }

    func setSleep(_ minutes:Int) {
        sleepDeadline = minutes > 0 ? Date().addingTimeInterval(Double(minutes)*60) : nil
    }

    private func checkSleep() {
        guard let deadline = sleepDeadline, deadline <= Date(), !busy else { return }
        sleepDeadline = nil
        if section == .vault { lock() }
        else if editorPresented { control("pause",true) }
        else { stopPlayback() }
        message = editorPresented ? "定时已到，已暂停播放并保留草稿。" : "定时已到，已停止播放。"
    }

    func setVolume(_ level:Double) {
        let next = min(1,max(0,level))
        guard next != volume else { return }
        volume = next
        if volume > 0 { lastVolume = volume }
        UserDefaults.standard.set(volume,forKey:"volume")
        control("volume",volume)
    }

    func mute() {
        if volume > 0 { lastVolume = volume; setVolume(0) }
        else { setVolume(lastVolume) }
    }

    func skip(_ direction:Int) {
        control("seek",min(duration,max(0,timeline.position + Double(direction * options.seekSeconds))))
    }

    func studyAccess(_ op:String,done:@escaping (Object)->Void) {
        guard playing?.kind == "video" else { done(["error":"仅支持普通视频"]); return }
        let token = playbackToken
        Bridge.send(["op":op,"token":token]) { reply in
            guard self.playbackToken == token, self.playing?.kind == "video" else {
                done(["error":"播放内容已切换"]); return
            }
            done(reply["value"] as? Object ?? ["error":reply.string("error")])
        }
    }

    func toggleBookmark(_ cue:Cue) {
        guard playing?.kind == "video" else { return }
        let token = playbackToken
        send(["op":"bookmark","ms":cue.milliseconds,"token":token],scoped:true) { value in
            if token == self.playbackToken { self.bookmarks = Set(value["bookmarks"] as? [Int] ?? []) }
        }
    }

    func jumpToSentence(_ cue:Cue) {
        if loopStart != nil { clearLoop() }
        control("seek",min(duration,max(0,cue.start+captionDelay)))
    }

    func loopSentence(_ cue:Cue) {
        guard playing?.kind == "video", duration >= 0.5 else { return }
        let start = min(duration-0.5,max(0,cue.start+captionDelay))
        let end = min(duration,max(start+0.5,cue.end+captionDelay))
        send(["op":"repeatRange","range":[start,end],"token":playbackToken],scoped:true) { _ in
            self.loopStart = start
            self.loopEnd = end
            self.control("seek",start)
            if self.paused { self.control("pause",false) }
        }
    }

    func markLoop() {
        guard playing != nil else { return }
        if loopEnd != nil { clearLoop(); return }
        let position = timeline.position
        guard let begin = loopStart else {
            if duration - position < 0.5 { message = "请在结束前至少半秒设置起点。"; return }
            loopStart = position
            planMusic()
            return
        }
        guard position-begin >= 0.5 else { message = "终点需比起点至少晚半秒。"; return }
        send(["op":"repeatRange","range":[begin,position],"token":playbackToken],scoped:true) { _ in
            self.loopEnd = position
            self.control("seek",begin)
        }
    }

    func clearLoop() {
        guard loopStart != nil else { return }
        send(["op":"repeatRange","range":NSNull(),"token":playbackToken],scoped:true) { _ in
            self.loopStart = nil
            self.loopEnd = nil
            self.planMusic()
        }
    }

    func applyPicture() {
        guard hardwareSurface else { return }
        let action: Object = ["type":"picture","value":adjustments.request]
        send(["op":"control","action":action,"token":playbackToken],scoped:true)
    }

    func selectTrack(_ index:Int) {
        guard !editorPresented, index != currentTrack else { return }
        send(["op":"control","token":playbackToken,"action":["type":"track","value":index] as Object],
             scoped:true) { reply in
            self.playbackToken = reply.string("token")
            self.currentTrack = Int(reply.number("track"))
            self.captionDelay = 0
            self.applyCues(reply["captions"] as? Object ?? [:])
            self.scanSubtitles()
            if self.task.flag("running") && self.playing?.isPublic == true { self.refreshCues() }
            self.readDiagnostics()
        }
    }

    func readDiagnostics() {
        guard !checkingInfo, playing != nil else { return }
        checkingInfo = true
        let token = playbackToken
        Bridge.send(["op":"control","action":["type":"statistics"],"token":token]) { reply in
            self.checkingInfo = false
            if token == self.playbackToken { self.diagnostics = reply["value"] as? Object ?? [:] }
        }
    }

    func refreshDevices() {
        guard playing?.isPublic == true else { return }
        send(["op":"outputs","token":playbackToken],scoped:true) { self.devices = $0.rows("devices") }
    }

    func route(_ id:String) {
        guard playing?.isPublic == true else { return }
        send(["op":"route","token":playbackToken,"device":id],scoped:true) { _ in self.outputDevice = id }
    }

    func applyEqualizer(_ value:Equalizer, individual:Bool? = nil) {
        guard value.valid else { return }
        guard let song = playing, song.kind == "music" else { options.equalizer = value; return }
        let remember = individual ?? songTone
        if remember && picksStore.readFailed { message = "请先修复音乐记录。"; return }
        var request = value.request
        request["op"] = "equalizer"
        request["token"] = playbackToken
        send(request,scoped:true) { _ in
            if remember || self.songTone {
                self.picks.edit(song.id) { $0.equalizer = remember ? value : nil }
                self.savePicks()
            }
            if !remember && individual == nil { self.options.equalizer = value }
            self.planMusic()
        }
    }
}
