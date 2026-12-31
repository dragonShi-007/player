import Foundation

struct ListeningSong: Codable, Hashable {
    let title: String
    let artist: String
}

struct ListeningYear: Codable {
    var days = [String:Double]()
    var songs = [ListeningSong:Double]()
    var total: Double { days.values.reduce(0,+) }
    var artists: [String:Double] {
        var totals = [String:Double]()
        for (song,seconds) in songs { totals[song.artist,default:0] += seconds }
        return totals
    }
}

struct ListeningHistory: Codable {
    var years = [Int:ListeningYear]()
    static var calendar: Calendar {
        var value = Calendar(identifier:.gregorian)
        value.timeZone = .current
        return value
    }
    static func day(_ date:Date,calendar:Calendar = calendar) -> String {
        String(format:"%04d-%02d-%02d",calendar.component(.year,from:date),
               calendar.component(.month,from:date),calendar.component(.day,from:date))
    }
    mutating func add(_ seconds:Double, song:ListeningSong, ending:Date, calendar:Calendar = calendar) {
        guard seconds > 0, seconds.isFinite else { return }
        var start = ending.addingTimeInterval(-seconds)
        while start < ending, let boundary = calendar.dateInterval(of:.day,for:start)?.end, boundary > start {
            let year = calendar.component(.year,from:start)
            let day = Self.day(start,calendar:calendar)
            let end = min(ending,boundary)
            let length = end.timeIntervalSince(start)
            years[year,default:ListeningYear()].days[day,default:0] += length
            years[year,default:ListeningYear()].songs[song,default:0] += length
            start = end
        }
    }
}

// Compare monotonic wall time with media progress. Seeking, sleep and stalled
// decoding cannot turn a jump of the playhead into hours of listening.
struct ListeningMeter {
    private var previous: (id:String,time:Double,position:Double,speed:Double)?
    private var allowance = 0.0
    mutating func reset() { previous = nil; allowance = 0 }
    mutating func sample(id:String, time:Double, position:Double, speed:Double, playing:Bool) -> Double {
        defer { previous = playing ? (id,time,position,speed) : nil }
        guard let p = previous, p.id == id, p.speed == speed, speed > 0 else { allowance = 0; return 0 }
        let elapsed = time-p.time, heard = (position-p.position)/speed
        guard elapsed > 0, elapsed <= 5, heard >= 0, heard <= elapsed+0.45 else { allowance = 0; return 0 }
        // libmpv reports discrete timestamps. Carry a small amount of unused
        // wall time forward so a pair of short/long polls counts accurately.
        let available = elapsed+allowance
        let credited = min(available,heard)
        allowance = playing ? min(0.45,available-credited) : 0
        return credited
    }
}

// Only title, artist, local day and duration are written. The playback ID is
// short-lived and never serialized. Writes are ordered, including clear/quit.
final class ListeningJournal {
    private let url: URL
    private let writer = DispatchQueue(label:"com.dao.listening",qos:.utility)
    private(set) var history = ListeningHistory()
    private var meter = ListeningMeter()
    private var dirty = false
    private var lastWrite = 0.0
    private(set) var readFailed = false
    var onError: ((String) -> Void)?

    init(directory:URL) {
        url = directory.appendingPathComponent("music").appendingPathComponent("listening-v1.json")
        guard FileManager.default.fileExists(atPath:url.path) else { return }
        do {
            let data = try Data(contentsOf:url,options:.mappedIfSafe)
            guard data.count <= 32 << 20 else { readFailed = true; return }
            history = try JSONDecoder().decode(ListeningHistory.self,from:data)
        } catch { readFailed = true }
    }

    @discardableResult
    func update(_ item:Media?, artist:String, playing:Bool, position:Double, speed:Double,
                now:Date = Date(), time:Double = ProcessInfo.processInfo.systemUptime) -> Double {
        guard !readFailed, let item = item, item.kind == "music" else { meter.reset(); return 0 }
        let seconds = meter.sample(id:item.id,time:time,position:position,speed:speed,playing:playing)
        guard seconds > 0 else { return 0 }
        let song = ListeningSong(title:item.title.isEmpty ? "未知歌曲" : item.title,
                                 artist:artist.isEmpty ? "未知歌手" : artist)
        history.add(seconds,song:song,ending:now)
        dirty = true
        if !playing || time-lastWrite >= 15 { flush(); lastWrite = time }
        return seconds
    }

    func reset() { meter.reset(); flush() }

    func clear() {
        meter.reset()
        history = ListeningHistory()
        dirty = true
        readFailed = false
        flush()
    }

    private func flush() {
        guard dirty else { return }
        dirty = false
        let snapshot = history, file = url
        writer.async {
            do {
                let data = try JSONEncoder().encode(snapshot)
                try FileManager.default.createDirectory(at:file.deletingLastPathComponent(),withIntermediateDirectories:true)
                try data.write(to:file,options:.atomic)
            } catch {
                DispatchQueue.main.async {
                    self.dirty = true
                    self.onError?("听歌统计保存失败，请检查存储空间和目录权限。")
                }
            }
        }
    }

    func drain(_ done:@escaping () -> Void) {
        reset()
        writer.async { DispatchQueue.main.async { done() } }
    }

    func finish() { reset(); writer.sync {} }
}
