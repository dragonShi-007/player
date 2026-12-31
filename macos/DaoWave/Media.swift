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

struct Media: Identifiable {
    let kind: String
    let row: Object
    var isPublic: Bool { kind == "music" || kind == "video" }
    var id: String { kind == "music" || kind == "import" ? row.string("path") : row.string("id") }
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
    let line: String

    static func read(_ document: Object, lyrics: String = "") -> [Cue] {
        let cues = document.rows("segments").compactMap { row -> Cue? in
            let original = row.string("text").isEmpty ? row.string("en") : row.string("text")
            let translation = row.string("zh")
            let line = [original, translation == original ? "" : translation].filter { !$0.isEmpty }.joined(separator: "\n")
            guard !line.isEmpty, row.number("end") > row.number("start") else { return nil }
            return Cue(start: row.number("start"), end: row.number("end"), line: line)
        }
        if !cues.isEmpty { return cues.sorted { $0.start < $1.start } }
        return sidecar(lyrics)
    }

    static func current(_ cues:[Cue], at time:Double) -> String {
        display(cues,at:time)?.line ?? ""
    }
}
