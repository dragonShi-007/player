import Foundation

// Encoded JPEG only. The serial poster worker checks the cache after dequeuing,
// so consecutive requests for the same frame share one FFmpeg invocation.
final class PosterCache: @unchecked Sendable {
    static let shared = PosterCache()
    private let entries = NSCache<NSString,NSData>()
    private let lock = NSLock()
    private var epoch = 0
    init() {
        entries.countLimit = 160
        entries.totalCostLimit = 24 << 20
    }

    static func key(_ item:Media,large:Bool) -> String? {
        guard item.kind == "video", !item.row.flag("missing"),
              !item.row.string("fileSignature").isEmpty else { return nil }
        return "\(large)/\(item.id)/\(item.row.string("fileSignature"))"
    }

    func clear() {
        lock.lock(); defer { lock.unlock() }
        epoch &+= 1
        entries.removeAllObjects()
    }

    func generation() -> Int {
        lock.lock(); defer { lock.unlock() }
        return epoch
    }

    func load(_ key:String, generation:Int, produce:() -> Data?) -> Data? {
        guard generation == self.generation() else { return nil }
        if let hit = entries.object(forKey:key as NSString) { return hit as Data }
        guard let bytes = produce(), !bytes.isEmpty else { return nil }
        lock.lock(); defer { lock.unlock() }
        guard generation == epoch else { return nil }
        if bytes.count <= 2 << 20 { entries.setObject(bytes as NSData,forKey:key as NSString,cost:bytes.count) }
        return bytes
    }
}

// Keep just the current grouping, and invalidate on a library or playlist
// change. Time updates, typing and scrolling do not reorder the whole library.
final class MusicGroups {
    struct Entry: Identifiable {
        let id: String
        let index: Int
        let track: Media
    }
    struct Page {
        let entries: [Entry]
        let playable: [Media]
    }
    private var view: MusicView?
    private var rows = [MusicGroup]()
    private var categoryPage: (query:String, groups:[MusicGroup])?
    private var selection: MusicGroup?
    private var lastPage: (MusicView,MusicGroup.Key?,String)?
    private var page: Page?
    private var smartYear = 0
    private var updated = 0.0

    func clear() {
        view = nil
        rows = []
        categoryPage = nil
        selection = nil
        page = nil
        lastPage = nil
    }

    func selected(_ id:MusicGroup.Key?) -> MusicGroup? {
        guard let id = id else { return nil }
        if selection?.id != id { selection = rows.first { $0.id == id } }
        return selection
    }

    // Keep at most one search result for the active artist/album/list page.
    func categories(matching query:String) -> [MusicGroup] {
        guard !query.isEmpty else { return rows }
        if let cached = categoryPage, cached.query == query { return cached.groups }
        let result = rows.filter { group in
            group.id.name.localizedCaseInsensitiveContains(query) ||
                group.id.detail.localizedCaseInsensitiveContains(query) ||
                group.tracks.contains { $0.matches(query) }
        }
        categoryPage = (query,result)
        return result
    }

    func picksChanged() {
        if view == .smart { clear() }
    }

    // Listening time changes continuously. Only rerank periodically while this
    // tab is open, or immediately after a library, favorite or history change.
    func smart(year:Int,now:Double = ProcessInfo.processInfo.systemUptime,
               build:() -> [MusicGroup]) -> [MusicGroup] {
        if view != .smart || smartYear != year || now - updated >= 15 {
            clear()
            rows = build()
            view = .smart
            smartYear = year
            updated = now
        }
        return rows
    }

    // Avoid filtering, enumerating and unpacking every track on lyric changes,
    // window resize and other updates that leave the displayed songs unchanged.
    func visible(_ tracks:[Media],mode:MusicView,group:MusicGroup.Key?,search:String) -> Page {
        let key = (mode,group,search)
        if let lastPage = lastPage, key == lastPage, let page = page { return page }
        var entries = [Entry]()
        var playable = [Media]()
        for track in tracks where track.matches(search) {
            entries.append(Entry(id:track.id,index:entries.count,track:track))
            if !track.row.flag("missing") { playable.append(track) }
        }
        let result = Page(entries:entries,playable:playable)
        page = result
        lastPage = key
        return result
    }

    func groups(_ mode:MusicView,tracks:[Media],lists:[SongList]) -> [MusicGroup] {
        if view != mode {
            clear()
            rows = MusicGroup.groups(tracks,view:mode,lists:lists)
            view = mode
        }
        return rows
    }
}

extension Media {
    var organization: Object { row["organization"] as? Object ?? [:] }
    var tags: [String] { organization["tags"] as? [String] ?? [] }
    var folder: String { organization.string("folder") }
}

// One cached result per browser. Byte totals, facets and matching are
// independent of the current frame, lyric, playback position and job progress.
final class VideoListing {
    struct Page {
        let items: [Media]
        let bytes: Int64
        let folders: [String]
    }
    private var previous: (String,String,String)?
    private var page: Page?
    private var names: [String]?
    func clear() { page = nil; previous = nil; names = nil }

    func visible(_ videos:[Media],trash:[Media],filter:String,folder:String,search:String) -> Page {
        let query = search.trimmingCharacters(in:.whitespacesAndNewlines)
        let key = (filter,folder,query)
        if let previous = previous, previous == key, let page = page { return page }
        let deleted = filter == "回收站"
        let items = (deleted ? trash : videos).filter { item in
            if !deleted && !folder.isEmpty && folder != item.folder { return false }
            if !query.isEmpty && !([item.title,item.folder] + item.tags).contains(where:{
                $0.localizedCaseInsensitiveContains(query)
            }) { return false }
            switch filter {
            case "收藏": return item.organization.flag("favorite")
            case "电影": return item.organization.string("kind") == "movie"
            case "剧集": return item.organization.string("kind") == "series"
            case "失效": return item.row.flag("missing")
            default: return true
            }
        }
        let folders = names ?? Set(videos.map(\.folder)).filter { !$0.isEmpty }.sorted()
        let bytes = items.reduce(Int64(0)) { $0 + Int64($1.row.number("bytes")) }
        let result = Page(items:items,bytes:bytes,folders:folders)
        previous = key
        names = folders
        page = result
        return result
    }
}

// Bridge replies are Foundation dictionaries. Materialize rows and split the
// recycle bin on the worker before publishing complete arrays to SwiftUI.
struct LibrarySnapshot {
    let roots: [String]
    let destination: String
    let music: [Media]?
    private(set) var videos = [Media]()
    private(set) var trash = [Media]()

    init(_ reply:Object) {
        roots = reply["roots"] as? [String] ?? []
        destination = reply.string("destination")
        music = (reply["music"] as? [Object])?.map { Media(kind:"music",row:$0) }
        for row in reply.rows("videos") {
            let item = Media(kind:"video",row:row)
            if row.number("deletedAt") > 0 { trash.append(item) }
            else { videos.append(item) }
        }
    }
}
