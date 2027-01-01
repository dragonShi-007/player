import Foundation

typealias Object = [String: Any]

extension Dictionary where Key == String, Value == Any {
    func string(_ key: String) -> String { self[key] as? String ?? "" }
    func number(_ key: String) -> Double { (self[key] as? NSNumber)?.doubleValue ?? 0 }
    func flag(_ key: String) -> Bool { self[key] as? Bool ?? false }
    func rows(_ key: String) -> [Object] { self[key] as? [Object] ?? [] }
}

enum SectionID: String, CaseIterable {
    case video = "视频库", music = "我的音乐", vault = "隐私库", ai = "本地 AI"
    var icon: String {
        switch self {
        case .video: return "film"
        case .music: return "music.note.list"
        case .vault: return "lock.shield"
        case .ai: return "waveform"
        }
    }
}

// An explicit play focuses the stage. Advancing a queue or falling back to
// another renderer must not interrupt browsing in this or a different library.
enum LibraryLayout {
    case expanded, compact

    static func matches(_ kind:String?, in section:SectionID) -> Bool {
        switch section {
        case .video: return kind == "video"
        case .music: return kind == "music"
        case .vault: return kind == "vault"
        case .ai: return false
        }
    }

    func opening(_ kind:String, in section:SectionID, continuing:Bool) -> Self {
        guard Self.matches(kind,in:section) else { return .expanded }
        return continuing ? self : .compact
    }
}

struct Media: Identifiable {
    let kind: String
    let row: Object
    var isPublic: Bool { kind == "music" || kind == "video" }
    var id: String { kind == "music" ? row.string("path") : row.string("id") }
    var title: String { row.string("title").isEmpty ? row.string("name") : row.string("title") }
    var summary: String {
        if row.flag("missing") { return "文件未连接" }
        if kind == "music" {
            let format = URL(fileURLWithPath:id).pathExtension.uppercased()
            return [artist,album,format].filter { !$0.isEmpty }.joined(separator:" · ")
        }
        let position = row.number("position")
        if position > 0 { return "上次播放 " + clockText(position) }
        if kind == "vault" { return "已加密" }
        return clockText(row.number("duration"))
    }
}

func clockText(_ seconds: Double) -> String {
    let t = Int(min(3599999, max(0, seconds)))
    if t >= 3600 { return String(format: "%d:%02d:%02d", t/3600, t/60%60, t%60) }
    return String(format: "%02d:%02d", t/60, t%60)
}

struct Cue {
    let start: Double
    var end: Double
    let original: String
    let translation: String
    var nonSpeech = false
    var words: [WordBeat] = []
    var milliseconds: Int { Int((min(360000,max(0,start))*1000).rounded()) }
    var line: String {
        translation.isEmpty || original.isEmpty || translation == original
            ? (original.isEmpty ? translation : original) : original + "\n" + translation
    }

    init(start:Double,end:Double,original:String,translation:String) {
        self.start = start
        self.end = end
        self.original = original
        self.translation = translation == original ? "" : translation
    }

    init(start:Double,end:Double,line:String) {
        let parts = line.components(separatedBy:"\n")
        func chinese(_ row:String) -> Bool {
            row.unicodeScalars.contains { (0x3400...0x9fff).contains($0.value) } &&
                !row.unicodeScalars.contains { (0x3040...0x30ff).contains($0.value) || (0xac00...0xd7af).contains($0.value) }
        }
        let zh = parts.filter(chinese)
        let other = parts.filter { !chinese($0) }
        if !zh.isEmpty && !other.isEmpty {
            self.init(start:start,end:end,original:other.joined(separator:"\n"),translation:zh.joined(separator:"\n"))
        } else {
            self.init(start:start,end:end,original:line,translation:"")
        }
    }

    static func read(_ document: Object, lyrics: String = "") -> [Cue] {
        let cues = document.rows("segments").compactMap { row -> Cue? in
            let original = row.string("text").isEmpty ? row.string("en") : row.string("text")
            let translation = row.string("zh")
            guard !original.isEmpty || !translation.isEmpty, row.number("end") > row.number("start") else { return nil }
            var cue = Cue(start:row.number("start"),end:row.number("end"),
                          original:original.isEmpty ? translation : original,translation:translation)
            cue.nonSpeech = row.flag("nonSpeech") && translation.isEmpty
            cue.words = WordBeat.read(row.rows("words"),in:cue.original,from:cue.start,to:cue.end)
            return cue
        }
        if !cues.isEmpty { return cues.sorted { $0.start < $1.start } }
        return sidecar(lyrics)
    }

    static func current(_ cues:[Cue], at time:Double) -> String {
        display(cues,at:time)?.line ?? ""
    }
}

enum VideoFiles {
    static let extensions = ["mp4", "m4v", "mov", "webm", "mkv", "avi", "wmv", "asf", "flv", "f4v", "mpg", "mpeg", "ts", "mts", "m2ts", "m2v", "vob", "3gp", "3g2", "ogv", "rm", "rmvb", "divx", "mxf"]

    static func scan(_ url:URL,excluding directories:[String]) -> [URL] {
        FinderMedia.scan([url],excluding:directories,videosOnly:true).video
    }
}
