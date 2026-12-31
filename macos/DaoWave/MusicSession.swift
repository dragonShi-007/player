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

struct MusicPicks: Codable {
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
    mutating func clearHistory() { recent.removeAll() }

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
        return [
            group("我喜欢的音乐","已收藏",favorites.compactMap { lookup[$0] }),
            group("最近播放","最近 100 首",recent.compactMap { lookup[$0] }),
            group("年度常听","按今年听歌时长",ranked.prefix(50).map { $0.0 }),
            group("最近添加","最近 50 首",Array(tracks.suffix(50).reversed()))
        ]
    }
}

// This separate file only holds references to public songs. Never write over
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
            guard picks.recent.count <= 100, Set(picks.recent).count == picks.recent.count,
                  Set(picks.favorites).count == picks.favorites.count else {
                readFailed = true
                return MusicPicks()
            }
            return picks
        } catch { readFailed = true; return MusicPicks() }
    }
    func save(_ picks:MusicPicks,failed:@escaping () -> Void) {
        guard !readFailed else { failed(); return }
        let url = file
        writer.async {
            do {
                let bytes = try JSONEncoder().encode(picks)
                guard bytes.count <= 16 << 20 else { DispatchQueue.main.async { failed() }; return }
                try FileManager.default.createDirectory(at:url.deletingLastPathComponent(),withIntermediateDirectories:true)
                try bytes.write(to:url,options:.atomic)
            } catch { DispatchQueue.main.async { failed() } }
        }
    }
    func drain(_ done:@escaping () -> Void) {
        writer.async { DispatchQueue.main.async { done() } }
    }

    func finish() { writer.sync {} }
}
