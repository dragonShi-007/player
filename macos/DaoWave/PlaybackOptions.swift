import Foundation

enum MusicOrder: String, Codable, CaseIterable {
    case sequential = "顺序播放", repeatList = "列表循环", repeatOne = "单曲循环", shuffled = "随机播放"

    func nextIndex(current:Int, count:Int, delta:Int, automatic:Bool) -> Int? {
        guard count > 0, (0..<count).contains(current), abs(delta) == 1 else { return nil }
        if automatic && self == .repeatOne { return current }
        let next = current + delta
        if self != .sequential { return (next + count) % count }
        return (0..<count).contains(next) ? next : nil
    }
}

enum VideoOrder: String, Codable, CaseIterable {
    case off = "播完停止", group = "仅同分组剧集", all = "当前列表"

    func permits(_ item:Media, _ next:Media) -> Bool {
        if self == .all { return true }
        guard self == .group, item.kind == "video", next.kind == "video",
              let a = item.row["organization"] as? Object,
              let b = next.row["organization"] as? Object else { return false }
        return a.string("kind") == "series" && b.string("kind") == "series" &&
            !a.string("folder").isEmpty && a.string("folder") == b.string("folder")
    }
}

// Coalesce mpv notifications at display speed. A throttled picture-in-picture
// frame must remain pending. A slow safety poll covers missed notifications.
struct FrameSchedule {
    private var revision: UInt64?
    private var submitted = 0.0

    mutating func take(_ current:UInt64, at now:Double, force:Bool, paused:Bool,
                       fps:Double, minimumInterval:Double = 0) -> Bool {
        let elapsed = now - submitted
        if !force {
            guard !paused, elapsed >= minimumInterval else { return false }
            // With high or unknown frame rates, a callback can land just
            // after a display tick. Keep polling mpv at the full cadence.
            if fps > 0 && fps < 50 && revision == current && elapsed < 0.25 { return false }
        }
        revision = current
        submitted = now
        return true
    }
}

// mpv can return the previous frame's time until an exact seek finishes.
// Ignore earlier polls while the command is queued, then bound the extra
// polling needed to refresh a paused frame.
struct VideoSeek {
    let target: Double
    private var submittedAt: TimeInterval?

    init(_ target:Double) { self.target = target }

    mutating func submitted(at now:TimeInterval = ProcessInfo.processInfo.systemUptime) {
        submittedAt = now
    }

    func settled(_ status:Object, at now:TimeInterval = ProcessInfo.processInfo.systemUptime) -> Bool {
        guard let submittedAt = submittedAt else { return false }
        let elapsed = now - submittedAt
        if elapsed >= 5 { return true }
        guard !status.flag("seeking") else { return false }
        // Back-to-back seeks can briefly report the previous position even
        // with seeking=false. Allow a few polls for the latest frame to land.
        return abs(status.number("time") - target) <= 0.25 || elapsed >= 0.6
    }
}

struct Equalizer: Codable, Equatable {
    static let frequencies = ["60","170","310","600","1k","3k","6k","12k","14k","16k"]
    static let presets: [(name:String, bands:[Double])] = [
        ("平直",[0,0,0,0,0,0,0,0,0,0]),
        ("人声",[-3,-2,0,2,3,4,2,1,0,-1]),
        ("低音",[6,4,2,1,0,0,0,0,0,0]),
        ("摇滚",[4,3,1,-2,-2,1,3,4,4,3]),
        ("古典",[2,1,0,0,0,1,1,2,2,1])
    ]
    var enabled = true
    var bands = presets[0].bands
    var gain = 0.0
    var name: String { Self.presets.first { $0.bands == bands }?.name ?? "自定义" }
    var request: Object {
        ["bands":enabled ? bands : Self.presets[0].bands,"gain":enabled ? gain : 0]
    }
    var valid: Bool {
        bands.count == Self.frequencies.count && bands.allSatisfy { (-12...12).contains($0) }
            && (-12...6).contains(gain)
    }
}

enum SongTransition: String, Codable, CaseIterable {
    case off, gapless, fade
    var label: String {
        switch self {
        case .off: return "普通切换"
        case .gapless: return "无缝播放"
        case .fade: return "交叉淡化"
        }
    }
}

enum LoudnessMode: String, Codable, CaseIterable {
    case off, quick, full
    var label: String {
        switch self {
        case .off: return "关闭"
        case .quick: return "快速 · 前 60 秒"
        case .full: return "全曲 · −16 LUFS"
        }
    }
}

struct MixOptions: Codable, Equatable {
    var transition = SongTransition.gapless
    var seconds = 3
    var normalization = LoudnessMode.off

    func plan(token:String, next:String?, suspended:Bool) -> Object {
        var request: Object = ["op":"audioPlan","token":token,"seconds":min(8,max(1,seconds)),
                               "transition":(suspended ? SongTransition.off : transition).rawValue,"normalization":normalization.rawValue]
        if let path = next, !suspended && transition != .off { request["next"] = path }
        return request
    }
}

struct PlaybackOptions: Codable {
    static let key = "DaoWave.playback.v1"
    static let rates: [Double] = [0.5,0.75,1,1.25,1.5,1.75,2,2.5,3]
    // Optional storage keeps settings written before these controls were added.
    private var mixing: MixOptions?
    var mix: MixOptions {
        get { mixing ?? MixOptions() }
        set { mixing = newValue }
    }
    var musicOrder = MusicOrder.sequential
    var videoOrder = VideoOrder.all
    enum Display: String, Codable, CaseIterable {
        case compatible = "兼容模式", metal = "Metal · SDR", edr = "Metal · 自动 HDR"
    }
    private var displayMode: Display?
    var display: Display {
        get { displayMode ?? .compatible }
        set { displayMode = newValue }
    }
    var videoSpeed = 1.0
    var systemControls = true
    var countMusic = true
    var equalizer = Equalizer()
    var captionSize = 19.0
    var captionBottom = 24.0
    var captionOpacity = 0.67
    private var highlightWords: Bool?
    var highlightVideo: Bool {
        get { highlightWords ?? true }
        set { highlightWords = newValue }
    }
    var showCaptions = true
    var seekSeconds = 10

    static func load(_ defaults: UserDefaults = .standard) -> Self {
        guard let data = defaults.data(forKey:key),
              var value = try? JSONDecoder().decode(Self.self,from:data) else { return Self() }
        if !(1...8).contains(value.mix.seconds) { value.mix.seconds = 3 }
        if !value.equalizer.valid { value.equalizer = Equalizer() }
        if !rates.contains(value.videoSpeed) { value.videoSpeed = 1 }
        if ![5,10,15,30].contains(value.seekSeconds) { value.seekSeconds = 10 }
        value.captionSize = min(36,max(13,value.captionSize))
        value.captionBottom = min(100,max(8,value.captionBottom))
        value.captionOpacity = min(1,max(0,value.captionOpacity))
        return value
    }

    func save(_ defaults: UserDefaults = .standard) {
        if let data = try? JSONEncoder().encode(self) { defaults.set(data,forKey:Self.key) }
    }
}

struct VideoAdjustments {
    var brightness = 100.0
    var contrast = 100.0
    var saturation = 100.0
    var sharpness = 0.0
    var request: Object {
        ["brightness":Int(brightness),"contrast":Int(contrast),"saturation":Int(saturation),"sharpness":Int(sharpness)]
    }
}

struct RecognitionOptions: Codable {
    static let key = "DaoWave.nativeAI.v1"
    static let languages = [
        ("mixed","混合语言 · 分段"),("auto","自动判断整首或整片"),
        ("zh","中文"),("yue","粤语"),("en","英语"),("ja","日语"),("ko","韩语"),
        ("fr","法语"),("de","德语"),("it","意大利语"),("es","西班牙语"),
        ("pt","葡萄牙语"),("ru","俄语"),("th","泰语"),("vi","越南语"),
        ("ar","阿拉伯语"),("hi","印地语")
    ]
    var video = "mixed"
    var music = "mixed"
    var vocals = false
    var enhance = true
    var cpu = false
    var soundFilter: Bool?
    var filterVideoSounds: Bool {
        get { soundFilter ?? true }
        set { soundFilter = newValue }
    }
    // Older saved preferences have no parallel key.
    var parallel: Bool?
    var allowParallel: Bool {
        get { parallel ?? true }
        set { parallel = newValue }
    }
    var original = false
    var mirror = "auto"

    static func load(_ defaults:UserDefaults = .standard) -> Self {
        guard let data = defaults.data(forKey:key),
              let settings = try? JSONDecoder().decode(Self.self,from:data),
              [settings.video,settings.music].allSatisfy({ code in languages.contains { $0.0 == code } }),
              ["china","official","auto"].contains(settings.mirror) else { return Self() }
        return settings
    }

    func save(_ defaults:UserDefaults = .standard) {
        if let data = try? JSONEncoder().encode(self) { defaults.set(data,forKey:Self.key) }
    }

    func request(_ op:String,token:String,song:Bool) -> Object {
        ["op":op,"token":token,"language":song ? music : video,"vocals":song && vocals,
         "soundFilter":op == "generate" && !song && filterVideoSounds,
         "enhance":song && enhance,"cpu":cpu,"parallel":allowParallel,"original":original,"mirror":mirror]
    }
}
