import Foundation

enum MusicView: String, CaseIterable {
    case all = "歌曲", lists = "歌单", smart = "智能", artists = "歌手", albums = "专辑"
}

struct SongList: Identifiable {
    let name: String
    let paths: [String]
    var id: String { name }

    init(_ row: Object) {
        name = row.string("name")
        paths = row["paths"] as? [String] ?? []
    }
}

struct MusicGroup: Identifiable {
    struct Key: Hashable {
        let name: String
        let detail: String
    }
    let id: Key
    let tracks: [Media]
    var unmatched = 0

    static func groups(_ tracks: [Media], view: MusicView, lists: [SongList]) -> [MusicGroup] {
        if view == .all { return [] }
        if view == .lists {
            let index = Dictionary(tracks.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
            return lists.map { list in
                let songs = list.paths.compactMap { index[$0] }
                return MusicGroup(id:Key(name:list.name,detail:""), tracks:songs, unmatched:list.paths.count - songs.count)
            }
        }
        let groups = Dictionary(grouping: tracks) { track -> Key in
            let artist = track.artist.isEmpty ? "未知歌手" : track.artist
            if view == .artists { return Key(name:artist,detail:"") }
            if track.album.isEmpty { return Key(name:"未知专辑",detail:"") }
            let owner = track.row.string("albumArtist")
            return Key(name:track.album,detail:owner.isEmpty ? artist : owner)
        }
        return groups.map { key, songs in
            let rows = view == .albums ? songs.sorted {
                let discA = max(1,$0.row.number("disc")), discB = max(1,$1.row.number("disc"))
                if discA != discB { return discA < discB }
                return $0.row.number("number") < $1.row.number("number")
            } : songs
            return MusicGroup(id:key,tracks:rows)
        }.sorted {
            let a = $0.id.name + "\n" + $0.id.detail
            let b = $1.id.name + "\n" + $1.id.detail
            return a.localizedStandardCompare(b) == .orderedAscending
        }
    }
}

extension Media {
    var artist: String { row.string("artist") }
    var album: String { row.string("album") }
    func matches(_ query: String) -> Bool {
        query.isEmpty || [title,artist,album,row.string("name")].contains { $0.localizedCaseInsensitiveContains(query) }
    }
}

// One background probe at a time. The tags cache is disposable and never holds
// cover bytes, lyrics or private library data. Refresh rechecks file identity.
final class MusicScanner {
    private let queue: OperationQueue = {
        let q = OperationQueue()
        q.maxConcurrentOperationCount = 1
        q.qualityOfService = .utility
        return q
    }()

    func cancel() { queue.cancelAllOperations() }

    func scan(_ rows:[Media], directory:URL, receive:@escaping ([Media]) -> Void) {
        queue.cancelAllOperations()
        guard !rows.isEmpty else { return }
        let op = BlockOperation()
        op.addExecutionBlock { [weak op] in
            let url = directory.appendingPathComponent("native-tags-v1.json")
            var previous = [String:Object]()
            if let data = try? Data(contentsOf:url,options:.mappedIfSafe), data.count <= 32 << 20,
               let doc = (try? JSONSerialization.jsonObject(with:data)) as? [String:Object] { previous = doc }
            var cache = [String:Object]()
            var result = rows
            var last = Date()
            var changed = previous.count != rows.count
            for (i,track) in rows.enumerated() {
                guard op?.isCancelled == false else { return }
                var row = track.row
                if let attributes = try? FileManager.default.attributesOfItem(atPath:track.id),
                   attributes[.type] as? FileAttributeType == .typeRegular,
                   let modified = attributes[.modificationDate] as? Date,
                   let bytes = attributes[.size] as? NSNumber {
                    let inode = (attributes[.systemFileNumber] as? NSNumber)?.stringValue ?? ""
                    let key = "\(inode)-\(bytes.stringValue)-\(modified.timeIntervalSince1970)"
                    var tags = previous[track.id] ?? [:]
                    if tags.string("key") != key {
                        changed = true
                        let reply = Bridge.call(["op":"musicTags","path":track.id])
                        tags = reply["value"] as? Object ?? [:]
                        if !tags.isEmpty { tags["key"] = key }
                    }
                    cache[track.id] = tags
                } else {
                    row["missing"] = true
                    cache[track.id] = previous[track.id]
                }
                if let tags = cache[track.id] {
                    for key in ["title","artist","album","albumArtist","duration","disc","number"] {
                        if let value = tags[key], !(value is NSNull) { row[key] = value }
                    }
                }
                result[i] = Media(kind:"music",row:row)
                if i < rows.count - 1 && i % 16 == 15 && Date().timeIntervalSince(last) > 0.55 {
                    last = Date()
                    let batch = result
                    DispatchQueue.main.async { receive(batch) }
                }
            }
            // A refresh triggered by the final callback cancels the previous
            // operation. Publish only once the offline tags have been saved.
            if changed, op?.isCancelled == false, let bytes = try? JSONSerialization.data(withJSONObject:cache),
               bytes.count <= 32 << 20 { try? bytes.write(to:url,options:.atomic) }
            guard op?.isCancelled == false else { return }
            let finished = result
            DispatchQueue.main.async { receive(finished) }
        }
        queue.addOperation(op)
    }
}
