import Foundation
#if os(macOS)
import Darwin
#endif

struct SpeechAlignment {
    let rows: [Cue]
    let rate: Double
    let offset: Double
    let matches: Int

    // Repeated dialogue is a poor clock. Require unique, well-spaced
    // evidence before correcting drift as well as a constant delay.
    private static func anchors(_ rows:[Cue]) -> [String:Double] {
        var result = [String:Double]()
        for row in rows {
            let text = row.original.precomposedStringWithCompatibilityMapping.lowercased()
                .filter { !$0.isWhitespace && !$0.isPunctuation }
            if text.count >= 5 { result[text] = result[text] == nil ? row.start : -1 }
        }
        return result.filter { $0.value >= 0 }
    }

    static func align(_ rows:[Cue],speech:[Cue],duration:Double) throws -> Self {
        func failure(_ text:String) -> NSError {
            NSError(domain:"DaoWave",code:1,userInfo:[NSLocalizedDescriptionKey:text])
        }
        func median(_ values:[Double]) -> Double { values.sorted()[values.count/2] }
        let reference = anchors(speech)
        var pairs = [(Double,Double)]()
        for (text,time) in anchors(rows) {
            if let target = reference[text] { pairs.append((time,target)) }
        }
        guard pairs.count >= 3 else { throw failure("至少需要三句不重复且能匹配的原文。") }
        pairs.sort { $0.0 < $1.0 }
        let span = pairs[pairs.count-1].0 - pairs[0].0
        var slopes = [Double]()
        if span >= 120 && pairs.count >= 5 {
            let edge = (pairs.count+2)/3
            let step = (edge+19)/20
            for i in stride(from:0,to:edge,by:step) {
                for j in stride(from:pairs.count-1,through:pairs.count-edge,by:-step) {
                    let distance = pairs[j].0-pairs[i].0
                    if distance > span/2 { slopes.append((pairs[j].1-pairs[i].1)/distance) }
                }
            }
        }
        let rate = slopes.isEmpty ? 1 : median(slopes)
        let offset = median(pairs.map { $0.1 - rate * $0.0 })
        let matches = pairs.filter { abs($0.1 - rate * $0.0 - offset) < 0.6 }.count
        guard abs(rate-1) <= 0.06, matches >= 3, matches*4 >= pairs.count*3 else {
            throw failure("匹配不稳定，已保留原时间轴。")
        }
        func adjust(_ t:Double) -> Double { min(duration,max(0,t*rate+offset)) }
        var last = 0.0
        let result = try rows.map { source -> Cue in
            let start = adjust(source.start), end = adjust(source.end)
            guard start >= last, end > start else { throw failure("校时后有字幕重叠或超出片长，未修改。") }
            var cue = Cue(start:start,end:end,original:source.original,translation:source.translation)
            cue.words = WordBeat.read(source.words.map { ["text":$0.text,"start":adjust($0.start),"end":adjust($0.end)] as Object },
                                      in:cue.original,from:start,to:end)
            last = end
            return cue
        }
        return Self(rows:result,rate:rate,offset:offset,matches:matches)
    }
}

// Run one packaged, local worker. Never put dialogue in argv, temporary files,
// preferences, a global search index, or a remote service.
final class StudyTask: @unchecked Sendable {
    private let process = Process()
    private let gate = LatestRequest()
    private let ticket: Int

    init() { ticket = gate.issue() }
    func cancel() {
        gate.invalidate()
        if process.isRunning { process.terminate() }
    }

    func start(_ config:Object,mode:String,rows:[Cue],index:Int,cpu:Bool,
               progress:@escaping (String)->Void,finish:@escaping (Object)->Void) {
        DispatchQueue.global(qos:.utility).async { [self] in
            guard gate.current(ticket) else { return }
            do {
                let request: Object = ["mode":mode,"lines":rows.map(\.original),"index":index,"cpu":cpu]
                let bytes = try JSONSerialization.data(withJSONObject:request)
                guard bytes.count <= 24 << 20 else { throw Failure("字幕内容超过 24 MiB") }
                let input = Pipe(), output = Pipe()
                process.executableURL = URL(fileURLWithPath:config.string("program"))
                process.arguments = ["--portable","--desktop","--study","--gguf",config.string("model")]
                var env = ProcessInfo.processInfo.environment
                for key in ["PYTHONHOME","PYTHONPATH"] { env.removeValue(forKey:key) }
                env["PYTHONUTF8"] = "1"
                env["PYTHONIOENCODING"] = "utf-8"
                process.environment = env
                process.standardInput = input
                process.standardOutput = output
                process.standardError = FileHandle.nullDevice
                process.qualityOfService = .utility
                guard gate.current(ticket) else { return }
                try process.run()
                defer { if process.isRunning { process.terminate() } }
                guard gate.current(ticket) else { return }
                let writer = input.fileHandleForWriting
                #if os(macOS)
                _ = fcntl(writer.fileDescriptor,F_SETNOSIGPIPE,1)
                #endif
                try writer.write(contentsOf:bytes)
                try writer.close()
                var buffer = Data(), result: Object?
                let pipe = output.fileHandleForReading
                while gate.current(ticket) {
                    let data = pipe.availableData
                    if data.isEmpty { break }
                    buffer.append(data)
                    if buffer.count > 24 << 20 { throw Failure("模型输出过长，请缩短字幕后重试。") }
                    while let split = buffer.firstIndex(of:10) {
                        let line = buffer[..<split]
                        if let packet = try? JSONSerialization.jsonObject(with:line) as? Object {
                            if let value = packet["result"] as? Object { result = value }
                            if packet.number("total") > 0 {
                                let label = "已检查 \(Int(packet.number("done"))) / \(Int(packet.number("total"))) 句"
                                DispatchQueue.main.async { if self.gate.current(self.ticket) { progress(label) } }
                            }
                        }
                        buffer.removeSubrange(...split)
                    }
                }
                process.waitUntilExit()
                guard process.terminationStatus == 0, let result = result else {
                    throw Failure("本地模型未生成有效结果，请检查配套引擎和内存后重试。")
                }
                DispatchQueue.main.async { if self.gate.current(self.ticket) { finish(result) } }
            } catch {
                let text = (error as? Failure)?.text ?? "学习引擎启动或通信失败，请检查本地安装。"
                DispatchQueue.main.async { if self.gate.current(self.ticket) { finish(["error":text]) } }
            }
        }
    }
    private struct Failure: Error {
        let text:String
        init(_ text:String) { self.text = text }
    }
}
