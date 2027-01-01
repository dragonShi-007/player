import Foundation

struct LyricDisplay: Equatable {
    let start: Double
    let end: Double
    let line: String
    let next: String
    let index: Int
    let words: [WordBeat]

    var primary: String { line.components(separatedBy:"\n").first ?? "" }
    var secondary: String {
        let translation = line.components(separatedBy:"\n").dropFirst().joined(separator:" ")
        return translation.isEmpty ? next : translation
    }

    func fraction(at time:Double) -> Double {
        min(1,max(0,(time-start)/max(0.01,end-start)))
    }
}

extension Cue {
    static func timestamp(_ input: Substring) -> Double? {
        let parts = input.replacingOccurrences(of:",",with:".").split(separator:":",omittingEmptySubsequences:false)
        guard (2...3).contains(parts.count), let seconds = Double(parts.last!), seconds.isFinite,
              (0..<60).contains(seconds), let minutes = Int(parts[parts.count-2]), (0...9999).contains(minutes)
        else { return nil }
        let hours = parts.count == 3 ? Int(parts[0]) : 0
        guard let hours = hours, (0...999).contains(hours) else { return nil }
        return Double(hours*3600 + minutes*60) + seconds
    }

    static func sidecar(_ text:String) -> [Cue] {
        guard !text.isEmpty else { return [] }
        let clean = text.replacingOccurrences(of:"\r\n",with:"\n").replacingOccurrences(of:"\r",with:"\n")
            .trimmingCharacters(in:CharacterSet(charactersIn:"\u{feff}").union(.whitespacesAndNewlines))
        if clean.first == "{", let doc = (try? JSONSerialization.jsonObject(with:Data(clean.utf8))) as? Object {
            return read(doc)
        }
        let lines = clean.components(separatedBy:"\n")
        if clean.contains("-->") {
            var segments = [Cue]()
            for (i,raw) in lines.enumerated() where raw.contains("-->") {
                let pair = raw.components(separatedBy:"-->")
                guard pair.count == 2, let start = timestamp(pair[0].trimmingCharacters(in:.whitespaces)[...]),
                      let right = pair[1].split(whereSeparator:{ $0.isWhitespace }).first,
                      let end = timestamp(right), end > start else { continue }
                let words = lines[(i+1)...].prefix { !$0.trimmingCharacters(in:.whitespaces).isEmpty && !$0.contains("-->") }
                if !words.isEmpty { segments.append(Cue(start:start,end:end,line:words.joined(separator:"\n"))) }
            }
            if !segments.isEmpty { return segments.sorted { $0.start < $1.start } }
        }
        var timed = [Double:[LRCLine]]()
        var offset = 0.0
        for raw in lines {
            var line = raw.trimmingCharacters(in:.whitespaces)[...]
            if line.lowercased().hasPrefix("[offset:"), line.last == "]",
               let ms = Double(line.dropFirst(8).dropLast()), ms.isFinite {
                offset = ms/1000
                continue
            }
            var starts = [Double]()
            while line.first == "[", let i = line.firstIndex(of:"]"),
                  let start = timestamp(line[line.index(after:line.startIndex)..<i]) {
                starts.append(start)
                line = line[line.index(after:i)...]
            }
            let words = line.trimmingCharacters(in:.whitespaces)
            for start in starts {
                if timed[start] == nil { timed[start] = [] }
                let part = LRCLine(words,start:start)
                if !part.text.isEmpty, timed[start]!.count < 2, !timed[start]!.contains(where:{ $0.text == part.text }) {
                    timed[start]!.append(part)
                }
            }
        }
        let times = timed.keys.sorted()
        var result = [Cue]()
        for (i,key) in times.enumerated() {
            guard let words = timed[key], !words.isEmpty else { continue }
            let boundary = i+1 < times.count ? times[i+1] : words.first?.finish ?? (key+12)
            var cue = Cue(start:key-offset,end:boundary-offset,line:words.map(\.text).joined(separator:"\n"))
            if let source = words.first(where:{ $0.text == cue.original }) {
                if let finish = source.finish { cue.end = min(cue.end,finish-offset) }
                cue.words = source.beats(from:cue.start,to:cue.end,offset:offset)
            }
            result.append(cue)
        }
        return result
    }

    // No title fallback. During instrumental gaps, both lines are empty.
    static func display(_ cues:[Cue], at time:Double) -> LyricDisplay? {
        var lo = 0, hi = cues.count
        while lo < hi {
            let mid = (lo + hi) / 2
            if cues[mid].start <= time { lo = mid + 1 } else { hi = mid }
        }
        guard lo > 0, time < cues[lo-1].end else { return nil }
        let active = cues[lo-1]
        let next = lo < cues.count ? (cues[lo].line.components(separatedBy:"\n").first ?? "") : ""
        return LyricDisplay(start:active.start,end:active.end,line:active.line,next:next,index:lo-1,words:active.words)
    }
}

// A draft keeps unparsed time fields until validation, so half-typed input
// cannot silently use the previous timestamp.
struct CueDraft {
    var from: String
    var to: String
    var original: String
    var translation: String

    private let initial: Cue

    init(_ cue:Cue) {
        initial = cue
        from = String(cue.start)
        to = String(cue.end)
        original = cue.original
        translation = cue.translation
    }

    static func validated(_ drafts:[CueDraft]) throws -> [Cue] {
        var result = [Cue]()
        var last = 0.0
        for (index,draft) in drafts.enumerated() {
            let text = draft.original.trimmingCharacters(in:.whitespacesAndNewlines)
            let zh = draft.translation.trimmingCharacters(in:.whitespacesAndNewlines)
            guard let start = Double(draft.from), let end = Double(draft.to),
                  start >= last, end > start, end <= 360000, !text.isEmpty,
                  text.count <= 6000, zh.count <= 6000 else {
                throw NSError(domain:"DaoWave",code:1,userInfo:[NSLocalizedDescriptionKey:
                    "请检查第 \(index+1) 行的文字和起止时间，相邻时间不能重叠。"])
            }
            var cue = Cue(start:start,end:end,original:text,translation:zh)
            cue.nonSpeech = draft.initial.nonSpeech && text == draft.initial.original && zh.isEmpty
            if text == draft.initial.original && start == draft.initial.start && end == draft.initial.end {
                cue.words = draft.initial.words
            }
            result.append(cue)
            last = end
        }
        return result
    }
}

extension Cue {
    var document: Object {
        var row:Object = ["text":original,"zh":translation,"start":start,"end":end]
        if nonSpeech { row["nonSpeech"] = true }
        if !words.isEmpty { row["words"] = words.map(\.row) }
        return row
    }

    static func srt(_ rows:[Cue]) -> String {
        func stamp(_ time:Double) -> String {
            let ms = Int((time*1000).rounded())
            return String(format:"%02d:%02d:%02d,%03d",ms/3600000,ms/60000%60,ms/1000%60,ms%1000)
        }
        return rows.enumerated().map { i,row in
            "\(i+1)\n\(stamp(row.start)) --> \(stamp(row.end))\n\(row.line)\n"
        }.joined(separator:"\n")
    }
}

extension Cue {
    static func matching(_ cues:[Cue],query:String) -> [Int] {
        let term = query.trimmingCharacters(in:.whitespacesAndNewlines)
        return cues.indices.filter { term.isEmpty || cues[$0].original.localizedCaseInsensitiveContains(term)
            || cues[$0].translation.localizedCaseInsensitiveContains(term) }
    }
}

extension Cue {
    // A translation updates a single row. Recognition events are ordered
    // and can be replayed from the beginning after an accelerator fallback.
    static func apply(_ changes:[Object], translating:Bool,to rows:inout [Cue]) {
        for change in changes {
            let i = Int(change.number("id"))
            if translating || change["zh"] != nil {
                guard rows.indices.contains(i), !change.string("zh").isEmpty else { continue }
                let old = rows[i]
                rows[i] = Cue(start:old.start,end:old.end,original:old.original,translation:change.string("zh"))
                rows[i].words = old.words
            } else if i == rows.count, change.number("end") > change.number("start") {
                var row = Cue(start:change.number("start"),end:change.number("end"),
                              original:change.string("text"),translation:"")
                row.words = WordBeat.read(change.rows("words"),in:row.original,from:row.start,to:row.end)
                rows.append(row)
            }
        }
    }
}
