import Foundation

// Finder events can arrive before the first library snapshot, or with a mix of
// folders and individual files. Walk them off the UI thread, without moving any.
struct FinderMedia {
    static let audioExtensions = ["mp3", "m4a", "m4b", "aac", "flac", "ogg", "oga", "opus", "wav", "aif", "aiff", "ape", "wma", "wv", "tta", "dsf", "dff", "mid", "midi"]
    static let limit = 1000
    var video = [URL]()
    var music = [URL]()
    var existing = [String]()
    var count: Int { video.count + music.count + existing.count }

    static func scan(_ urls:[URL],excluding directories:[String],known:[String:String] = [:],
                     videosOnly:Bool = false) -> FinderMedia {
        let roots = directories.filter { !$0.isEmpty }.map {
            URL(fileURLWithPath:$0).resolvingSymlinksInPath().standardizedFileURL.path
        }
        let keys: Set<URLResourceKey> = [.isRegularFileKey,.isSymbolicLinkKey,.isDirectoryKey,.isPackageKey]
        var result = FinderMedia()
        var seen = Set<String>()
        func accept(_ url:URL, direct:Bool) -> Bool {
            guard let attrs = try? url.resourceValues(forKeys:keys), attrs.isSymbolicLink != true,
                  attrs.isPackage != true else { return false }
            let ext = url.pathExtension.lowercased()
            if attrs.isRegularFile == true && !VideoFiles.extensions.contains(ext)
                && (videosOnly || !audioExtensions.contains(ext)) { return false }
            let file = url.resolvingSymlinksInPath().standardizedFileURL
            let path = file.path
            if direct, attrs.isRegularFile == true, let id = known[path] {
                if seen.insert(path).inserted { result.existing.append(id) }
                return false
            }
            guard !roots.contains(where:{ path == $0 || path.hasPrefix($0 + "/") }),
                  !file.pathComponents.contains("DaoWave Private"),
                  !file.pathComponents.contains("Player Videos") else { return false }
            if attrs.isDirectory == true { return true }
            guard attrs.isRegularFile == true, seen.insert(path).inserted else { return false }
            if VideoFiles.extensions.contains(ext) { result.video.append(file) }
            else { result.music.append(file) }
            return false
        }
        for url in urls where url.isFileURL && ["","localhost"].contains(url.host ?? "") {
            if result.count > limit { break }
            guard accept(url,direct:true), let iterator = FileManager.default.enumerator(at:url,
                includingPropertiesForKeys:Array(keys),options:[.skipsHiddenFiles,.skipsPackageDescendants]) else { continue }
            let videoStart = result.video.count, musicStart = result.music.count
            for case let file as URL in iterator {
                if !accept(file,direct:false) { iterator.skipDescendants() }
                if result.count > limit { break }
            }
            result.video[videoStart...].sort { $0.path.localizedStandardCompare($1.path) == .orderedAscending }
            result.music[musicStart...].sort { $0.path.localizedStandardCompare($1.path) == .orderedAscending }
        }
        return result
    }
}

// Only counts may leave the application. Queue titles and error messages
// include names or paths which must never appear on the lock screen.
struct TaskSummary {
    var completed = 0
    var failed = 0
    mutating func record(from old:Object,to new:Object) {
        completed += max(0,Int(new.number("completed") - old.number("completed")))
        failed += max(0,Int(new.number("failed") - old.number("failed")))
    }
    var body: String? {
        guard completed + failed > 0 else { return nil }
        return [completed > 0 ? "\(completed) 项已完成" : nil,
                failed > 0 ? "\(failed) 项失败" : nil].compactMap { $0 }.joined(separator:"，")
    }
}

enum DesktopAction: UInt32, CaseIterable {
    case toggle = 1, previous, next, quieter, louder, restore
    var title: String {
        switch self {
        case .toggle: return "播放或暂停"
        case .previous: return "上一首或上一集"
        case .next: return "下一首或下一集"
        case .quieter: return "减小音量"
        case .louder: return "增大音量"
        case .restore: return "显示主窗口"
        }
    }
    var shortcut: String {
        switch self {
        case .toggle: return "空格"
        case .previous: return "←"
        case .next: return "→"
        case .quieter: return "↓"
        case .louder: return "↑"
        case .restore: return "D"
        }
    }
    func allowed(_ media:Media?,section:SectionID,blocked:Bool) -> Bool {
        self == .restore || (!blocked && section != .vault && media?.isPublic == true)
    }
}
