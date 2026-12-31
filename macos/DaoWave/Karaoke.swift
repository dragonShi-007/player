import Foundation

// Offsets here are Swift Character positions, not Python code points or
// UTF-16 indices. Match the words in order so emoji and repeats stay intact.
struct WordBeat: Equatable {
    let text: String
    let start: Double
    let end: Double
    let lower: Int
    let upper: Int
    var row: Object { ["text":text,"start":start,"end":end] }

    static func read(_ rows:[Object],in text:String,from start:Double,to end:Double) -> [Self] {
        guard !rows.isEmpty, rows.count <= 6000, text.count <= 6000 else { return [] }
        var cursor = text.startIndex
        var offset = 0, previous = start
        var result = [Self]()
        for row in rows {
            let token = row.string("text").trimmingCharacters(in:.whitespacesAndNewlines)
            guard !token.isEmpty, let a = row["start"] as? NSNumber, let b = row["end"] as? NSNumber,
                  a.doubleValue.isFinite, b.doubleValue.isFinite,
                  let r = text.range(of:token,range:cursor..<text.endIndex) else { return [] }
            let begin = max(previous,a.doubleValue), finish = min(end,b.doubleValue)
            guard finish > begin else { return [] }
            let lower = offset + text.distance(from:cursor,to:r.lowerBound)
            offset = lower + text.distance(from:r.lowerBound,to:r.upperBound)
            result.append(Self(text:String(text[r]),start:begin,end:finish,lower:lower,upper:offset))
            previous = finish
            cursor = r.upperBound
        }
        return result
    }

    // Highlight one whole grapheme at a time. Respect the rests between
    // timed words. Untimed LRC and SRT lines can only approximate their beat.
    static func prefix(in text:String,beats:[Self],start:Double,end:Double,time:Double) -> Int {
        guard time >= start else { return 0 }
        let count = text.count
        guard time < end else { return count }
        func portion(_ n:Int,_ a:Double,_ b:Double) -> Int {
            guard n > 0, time >= a, b > a else { return 0 }
            return min(n,Int(Double(n) * min(1,(time-a)/(b-a)))+1)
        }
        guard !beats.isEmpty else { return portion(count,start,end) }
        var previous = 0
        for beat in beats {
            if time < beat.start { return min(count,previous) }
            if time < beat.end {
                return min(count,beat.lower+portion(beat.upper-beat.lower,beat.start,beat.end))
            }
            previous = beat.upper
        }
        return count
    }
}

struct LRCLine {
    let text: String
    let words: [Object]
    let finish: Double?
    private static let tags = try! NSRegularExpression(pattern:#"<(?:\d+:)?\d+:\d+(?:[.,]\d+)?>"#)

    init(_ raw:String, start:Double) {
        let matches = Self.tags.matches(in:raw,range:NSRange(raw.startIndex...,in:raw))
        guard !matches.isEmpty else { text = raw; words = []; finish = nil; return }
        var plain = "", rows = [Object]()
        var last = start, cursor = raw.startIndex, valid = true
        func append(_ piece:Substring,until next:Double?) {
            plain += piece
            let value = piece.trimmingCharacters(in:.whitespaces)
            if !value.isEmpty {
                rows.append(["start":last,"end":next ?? Double.greatestFiniteMagnitude,"text":value])
            }
        }
        for match in matches {
            guard let range = Range(match.range,in:raw),
                  let next = Cue.timestamp(raw[range].dropFirst().dropLast()) else { continue }
            if next < last { valid = false }
            append(raw[cursor..<range.lowerBound],until:next)
            cursor = range.upperBound
            last = next
        }
        append(raw[cursor...],until:nil)
        text = plain.trimmingCharacters(in:.whitespaces)
        words = valid ? rows : []
        finish = valid && cursor == raw.endIndex && last > start ? last : nil
    }

    func beats(from start:Double,to end:Double,offset:Double) -> [WordBeat] {
        let adjusted: [Object] = words.map {
            ["text":$0.string("text"),"start":$0.number("start")-offset,"end":min(end,$0.number("end")-offset)]
        }
        return WordBeat.read(adjusted,in:text,from:start,to:end)
    }
}
