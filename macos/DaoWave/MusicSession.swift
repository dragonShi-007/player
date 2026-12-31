import Foundation

// Queue edits change the live playback order, never the source playlist.
// An item has exactly one place, including when moved from earlier in the list.
enum QueueEdit {
    case next(Media), append(Media), move(String,onto:String), remove(String), trim

    func apply(to tracks:[Media], current:String) -> [Media]? {
        guard let index = tracks.firstIndex(where:{ $0.id == current }),
              tracks.allSatisfy({ $0.kind == "music" }) else { return nil }
        var rows = tracks
        switch self {
        case .next(let track), .append(let track):
            guard track.kind == "music", !track.row.flag("missing"), track.id != current,
                  !track.id.isEmpty else { return nil }
            rows.removeAll { $0.id == track.id }
            if case .next = self, let anchor = rows.firstIndex(where:{ $0.id == current }) {
                rows.insert(track,at:anchor+1)
            } else { rows.append(track) }
        case .move(let id,let target):
            guard id != target, let source = rows.firstIndex(where:{ $0.id == id }),
                  let destination = rows.firstIndex(where:{ $0.id == target }) else { return nil }
            let item = rows.remove(at:source)
            rows.insert(item,at:destination)
        case .remove(let id):
            guard id != current, let source = rows.firstIndex(where:{ $0.id == id }) else { return nil }
            rows.remove(at:source)
        case .trim:
            rows.removeSubrange((index+1)...)
        }
        return rows
    }
}

// Library edits are independent from the disposable file-tag cache. Never
// rewrite the source audio or keep a reference to the original cover image.
struct SongTags: Codable, Equatable {
    var title: String
    var artist: String
    var album: String
    var albumArtist: String
    var disc: Int
    var number: Int

    init(_ item: Media) {
        title = item.title
        artist = item.artist
        album = item.album
        albumArtist = item.row.string("albumArtist")
        disc = Int(min(999,max(0,item.row.number("disc"))))
        number = Int(min(9999,max(0,item.row.number("number"))))
    }
    var valid: Bool {
        !title.trimmingCharacters(in:.whitespacesAndNewlines).isEmpty &&
        [title,artist,album,albumArtist].allSatisfy { $0.utf8.count <= 8192 && !$0.contains("\0") } &&
        (0...999).contains(disc) && (0...9999).contains(number)
    }
}

struct SongProfile: Codable, Equatable {
    var tags: SongTags?
    var cover: UUID?
    var equalizer: Equalizer?
    var delay: Double?
    var plays: Int?

    var valid: Bool {
        tags?.valid != false && equalizer?.valid != false &&
        (-10...10).contains(delay ?? 0) && (0...1_000_000_000).contains(plays ?? 0)
    }
    static func artwork(_ id:UUID, in data:URL) -> URL {
        data.appendingPathComponent("music/artwork-v1/\(id.uuidString).jpg")
    }
    func apply(_ item:Media, in data:URL) -> Media {
        guard item.kind == "music" else { return item }
        var row = item.row
        if let tags = tags {
            row["title"] = tags.title
            row["album"] = tags.album
            row["artist"] = tags.artist
            row["albumArtist"] = tags.albumArtist
            row["disc"] = tags.disc
            row["number"] = tags.number
        }
        row["customArt"] = cover.map { Self.artwork($0,in:data).path }
        return Media(kind:"music",row:row)
    }
}

struct PlayCounter {
    private var elapsed = 0.0
    private var counted = false

    // Count real listening time once per opening, not seeks or time spent paused.
    mutating func record(seconds:Double, duration:Double) -> Bool {
        guard !counted, seconds > 0 else { return false }
        elapsed += seconds
        guard elapsed >= (duration > 0 ? min(30,duration/2) : 30) else { return false }
        counted = true
        return true
    }
}

struct MusicPicks: Codable {
    private var profiles: [String:SongProfile]?
    var validProfiles: Bool {
        profiles?.allSatisfy { !$0.key.isEmpty && !$0.key.contains("\0") && $0.value.valid } ?? true
    }
    var artworkIDs: Set<UUID> { Set(profiles?.values.compactMap(\.cover) ?? []) }
    func profile(_ id:String) -> SongProfile { profiles?[id] ?? SongProfile() }
    func decorated(_ item:Media,in directory:URL) -> Media {
        profiles?[item.id]?.apply(item,in:directory) ?? item
    }
    mutating func edit(_ id:String, _ change:(inout SongProfile) -> Void) {
        var value = profile(id)
        change(&value)
        guard !id.isEmpty, value.valid else { return }
        if profiles == nil { profiles = [:] }
        profiles?[id] = value == SongProfile() ? nil : value
    }
    mutating func remap(_ id:String, to new:String?) {
        guard id != new else { return }
        func updated(_ items:[String]) -> [String] {
            var seen = Set<String>()
            return items.compactMap { $0 == id ? new : $0 }.filter { seen.insert($0).inserted }
        }
        favorites = updated(favorites)
        recent = updated(recent)
        if let previous = profiles?.removeValue(forKey:id), let new = new { profiles?[new] = previous }
    }

    private(set) var favorites = [String]()
    private(set) var recent = [String]()

    mutating func toggle(_ song:Media) {
        guard song.kind == "music", !song.id.isEmpty else { return }
        if favorites.contains(song.id) { favorites.removeAll { $0 == song.id } }
        else { favorites.insert(song.id,at:0) }
    }
    mutating func heard(_ song:Media) {
        guard song.kind == "music", !song.id.isEmpty, recent.first != song.id else { return }
        recent.removeAll { $0 == song.id }
        recent.insert(song.id,at:0)
        if recent.count > 100 { recent.removeLast(recent.count-100) }
    }
    mutating func clearHistory() {
        recent.removeAll()
        guard let ids = profiles?.keys else { return }
        for id in Array(ids) where profile(id).plays != nil {
            edit(id) { $0.plays = nil }
        }
    }

    func groups(_ tracks:[Media],year:ListeningYear) -> [MusicGroup] {
        let lookup = Dictionary(tracks.map { ($0.id,$0) },uniquingKeysWith:{ first,_ in first })
        func group(_ name:String,_ detail:String,_ rows:[Media]) -> MusicGroup {
            MusicGroup(id:.init(name:name,detail:detail),tracks:rows)
        }
        let ranked = tracks.compactMap { song -> (Media,Double)? in
            let key = ListeningSong(title:song.title,artist:song.artist.isEmpty ? "未知歌手" : song.artist)
            guard let seconds = year.songs[key], seconds > 0 else { return nil }
            return (song,seconds)
        }.sorted { $0.1 > $1.1 }
        let frequent = tracks.filter { (profile($0.id).plays ?? 0) > 0 }.sorted {
            (profile($0.id).plays ?? 0) > (profile($1.id).plays ?? 0)
        }
        return [
            group("我喜欢的音乐","已收藏",favorites.compactMap { lookup[$0] }),
            group("最近播放","最近 100 首",recent.compactMap { lookup[$0] }),
            group("年度常听","按今年听歌时长",ranked.prefix(50).map { $0.0 }),
            group("最近添加","最近 50 首",Array(tracks.suffix(50).reversed())),
            group("播放最多","按有效播放次数",Array(frequent.prefix(50)))
        ]
    }
}

// Only public songs can have library profiles. Never write over
// an unreadable collection, and serialize saves so that rapid toggles cannot race.
final class PicksStore {
    private let file: URL
    private let writer = DispatchQueue(label:"com.dao.music.picks",qos:.utility)
    private(set) var readFailed = false
    init(directory:URL) {
        file = directory.appendingPathComponent("music/picks-v1.json")
    }

    func load() -> MusicPicks {
        guard FileManager.default.fileExists(atPath:file.path) else { return MusicPicks() }
        do {
            let bytes = try Data(contentsOf:file,options:.mappedIfSafe)
            guard bytes.count <= 16 << 20 else { readFailed = true; return MusicPicks() }
            let picks = try JSONDecoder().decode(MusicPicks.self,from:bytes)
            guard picks.validProfiles, picks.recent.count <= 100, Set(picks.recent).count == picks.recent.count,
                  Set(picks.favorites).count == picks.favorites.count else {
                readFailed = true
                return MusicPicks()
            }
            return picks
        } catch { readFailed = true; return MusicPicks() }
    }
    func save(_ picks:MusicPicks,discard:Set<UUID> = [],failed:@escaping () -> Void) {
        guard !readFailed else { failed(); return }
        let url = file
        writer.async {
            do {
                let bytes = try JSONEncoder().encode(picks)
                guard bytes.count <= 16 << 20 else { DispatchQueue.main.async { failed() }; return }
                try FileManager.default.createDirectory(at:url.deletingLastPathComponent(),withIntermediateDirectories:true)
                try bytes.write(to:url,options:.atomic)
                if !discard.isEmpty {
                    let root = url.deletingLastPathComponent().deletingLastPathComponent()
                    for id in discard.subtracting(picks.artworkIDs) {
                        let image = SongProfile.artwork(id,in:root)
                        let folder = image.deletingLastPathComponent()
                        guard let attributes = try? folder.resourceValues(forKeys:[.isSymbolicLinkKey]),
                              attributes.isSymbolicLink == false else { continue }
                        try? FileManager.default.removeItem(at:image)
                    }
                }
            } catch { DispatchQueue.main.async { failed() } }
        }
    }
    func drain(_ done:@escaping () -> Void) {
        writer.async { DispatchQueue.main.async { done() } }
    }

    func finish() { writer.sync {} }
}

#if canImport(AudioToolbox)
import AudioToolbox
#endif

struct SongQuality {
    var rate = 0.0
    var bits = 0
    var bitrate = 0.0

    // Only report the source precision. libmpv can decode 16 and 24-bit
    // recordings to the very same float format before applying filters.
    static func read(path:String, duration:Double) -> Self {
        var result = Self()
        let url = URL(fileURLWithPath:path)
        guard url.isFileURL, (path as NSString).isAbsolutePath,
              let props = try? url.resourceValues(forKeys:[.isRegularFileKey,.isSymbolicLinkKey,.fileSizeKey]),
              props.isRegularFile == true, props.isSymbolicLink != true else { return result }
        if duration > 0, let size = props.fileSize { result.bitrate = Double(size)*8/duration }
        // STREAMINFO stores the original precision, including less common
        // FLAC depths that cannot be described by the four ALAC flag values.
        if url.pathExtension.lowercased() == "flac", let file = try? FileHandle(forReadingFrom:url) {
            defer { try? file.close() }
            if let bytes = try? file.read(upToCount:42), bytes.count == 42,
               bytes.starts(with:[0x66,0x4c,0x61,0x43]), bytes[4] & 0x7f == 0,
               bytes[5] == 0, bytes[6] == 0, bytes[7] == 34 {
                let hz = Int(bytes[18])*4096 + Int(bytes[19])*16 + Int(bytes[20] >> 4)
                let depth = Int(bytes[20] & 1)*16 + Int(bytes[21] >> 4) + 1
                if hz > 0 && depth >= 4 {
                    result.rate = Double(hz)
                    result.bits = depth
                    return result
                }
            }
        }
        #if canImport(AudioToolbox)
        guard ["flac","aif","aiff","wav","m4a","m4b"].contains(url.pathExtension.lowercased()) else { return result }
        var file: AudioFileID?
        guard AudioFileOpenURL(url as CFURL,.readPermission,0,&file) == noErr, let handle = file else { return result }
        defer { AudioFileClose(handle) }
        var stream = AudioStreamBasicDescription()
        var size = UInt32(MemoryLayout.size(ofValue:stream))
        guard AudioFileGetProperty(handle,kAudioFilePropertyDataFormat,&size,&stream) == noErr else { return result }
        result.rate = stream.mSampleRate
        switch stream.mFormatID {
        case kAudioFormatLinearPCM: result.bits = Int(stream.mBitsPerChannel)
        case kAudioFormatAppleLossless, kAudioFormatFLAC:
            // ALAC and FLAC use the same source-depth flag values (1...4).
            result.bits = [1:16,2:20,3:24,4:32][Int(stream.mFormatFlags)] ?? Int(stream.mBitsPerChannel)
        default: break
        }
        #endif
        return result
    }

    func label(_ stats:Object) -> String {
        var fields = [stats.string("audio").uppercased()]
        let hz = rate > 0 ? rate : stats.number("sampleRate")
        if hz > 0 { fields.append(String(format:"%g kHz",hz/1000)) }
        if bits > 0 { fields.append("\(bits) bit") }
        let bps = stats.number("audioRate")
        if bps > 0 { fields.append(String(format:"%.0f kbps",bps/1000)) }
        else if bitrate > 0 { fields.append(String(format:"≈%.0f kbps",bitrate/1000)) }
        return fields.filter { !$0.isEmpty }.joined(separator:" · ")
    }
}
