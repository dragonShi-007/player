import Foundation

// Keep the authoritative position for seeking and history. Only the visual
// clock corrects small audio timestamp errors gradually between status polls.
struct PlaybackClock {
    private(set) var position = 0.0
    private var sampledAt = 0.0
    private var rate = 0.0
    private var correction = 0.0
    private static let settle = 0.16

    mutating func sample(_ seconds:Double, rate newRate:Double, at now:Double) {
        let drift = estimate(at:now) - seconds
        // Ignore old samples after a stall, pause, rate change, seek or track change.
        let continuous = rate > 0 && newRate == rate && now >= sampledAt && now - sampledAt < 0.5
        correction = continuous && abs(drift) < min(0.10,rate*0.10) ? drift : 0
        sampledAt = now
        position = seconds
        rate = newRate
    }

    func estimate(at now:Double) -> Double {
        let elapsed = min(0.5,max(0,now - sampledAt))
        return position + elapsed*rate + correction*max(0,1-elapsed/Self.settle)
    }
}

// Keep the original turntable proportions. Interpolate the measured bands
// around a full turn, including the join from the last band to the first.
struct SpectrumRing {
    static let discFraction: CGFloat = 0.78
    static let innerFraction: CGFloat = 0.797
    static let count = 180
    static let spokes = (0..<count).map { Spoke(index:$0) }

    struct Spoke {
        private let x, y, fraction: CGFloat
        private let band, next: Int

        init(index:Int) {
            let turn = Double(index) / Double(count)
            let angle = Double.pi + turn * 2 * Double.pi
            x = CGFloat(cos(angle))
            y = CGFloat(sin(angle))
            let position = turn * Double(SpectrumBlock.bands)
            band = Int(position)
            next = (band + 1) % SpectrumBlock.bands
            fraction = CGFloat(position - Double(band))
        }

        func level(_ values:[Float]?) -> CGFloat {
            guard let values = values, values.count == SpectrumBlock.bands else { return 0 }
            return CGFloat(values[band]) * (1 - fraction) + CGFloat(values[next]) * fraction
        }

        func point(_ radius:CGFloat) -> CGPoint { CGPoint(x:x*radius,y:y*radius) }
    }
}

// 1024-sample Hann windows, 20 measurements/second, logarithmic bands.
// No synthetic input, microphone access, or changes to the libmpv audio chain.
struct SpectrumBlock {
    static let rate = 16000
    static let length = 16
    static let bands = 32
    private static let n = 1024
    static let measurements = 20
    private static let hop = rate / measurements
    private static let window = (0..<n).map { 0.5 - 0.5*cos(2 * .pi * Double($0)/Double(n-1)) }
    private static let cosines = (0..<n/2).map { cos(2 * .pi * Double($0)/Double(n)) }
    private static let sines = (0..<n/2).map { -sin(2 * .pi * Double($0)/Double(n)) }
    private static let offsets: [Int] = {
        var positions = [Int]()
        for i in 0..<n {
            var value = i, index = 0
            for _ in 0..<10 { index = 2*index + (value & 1); value >>= 1 }
            positions.append(index)
        }
        return positions
    }()
    private static let edges: [Int] = {
        var bins = [2]
        for i in 1...bands {
            let value = Int((2*pow(256.0,Double(i)/Double(bands))).rounded())
            bins.append(max(value,bins[i-1]+1))
        }
        return bins
    }()

    let start: Int
    let frames: [[Float]]

    // Prime a seek from just before the destination, even deep into a song.
    // Leave three seconds of measured audio while preparing the next window.
    static func window(at time:Double,current:Int?) -> Int {
        if let start = current, time >= Double(start), time < Double(start + length - 3) {
            return start
        }
        return max(0,Int(time)-1)
    }

    func levels(at time:Double) -> [Float]? {
        let offset = time-Double(start)
        guard offset >= 0, offset < Double(Self.length) else { return nil }
        let sample = offset * Double(Self.measurements)
        let index = Int(sample)
        guard frames.indices.contains(index) else { return nil }
        let first = frames[index]
        guard index+1 < frames.count else { return first }
        // Interpolate in time before mapping the 32 bands onto the 180 spokes.
        let fraction = Float(sample - Double(index))
        if fraction == 0 { return first }
        let second = frames[index+1]
        var levels = first
        for i in levels.indices {
            levels[i] += (second[i] - first[i]) * fraction
        }
        return levels
    }

    static func analyze(_ pcm:Data,start:Int,preview:((Self) -> Void)? = nil,
                        cancelled:() -> Bool = { false }) -> Self {
        let samples = pcm.withUnsafeBytes { (raw:UnsafeRawBufferPointer) in
            // A slice of Data need not be aligned, or end on a complete sample.
            (0..<min(rate*length,raw.count/2)).map { i in
                let bits = UInt16(raw[2*i]) | (UInt16(raw[2*i+1]) << 8)
                return Double(Int16(bitPattern:bits))/32768
            }
        }
        var frames = [[Float]]()
        var real = [Double](repeating:0,count:n), imag = real
        var smooth = [Float](repeating:0,count:bands)
        for base in stride(from:0,to:samples.count,by:hop) {
            if cancelled() { break }
            for i in 0..<n {
                real[offsets[i]] = i+base < samples.count ? samples[base+i]*window[i] : 0
                imag[i] = 0
            }
            var step = 1
            while step < n {
                let width = step*2, strideSize = n/width
                for block in stride(from:0,to:n,by:width) {
                    for i in 0..<step {
                        let left = block+i, right = left+step, k = i*strideSize
                        let a = real[right]*cosines[k] - imag[right]*sines[k]
                        let b = real[right]*sines[k] + imag[right]*cosines[k]
                        real[right] = real[left]-a
                        imag[right] = imag[left]-b
                        real[left] += a
                        imag[left] += b
                    }
                }
                step = width
            }
            for band in 0..<bands {
                var energy = 0.0
                for bin in edges[band]..<edges[band+1] {
                    energy += real[bin]*real[bin] + imag[bin]*imag[bin]
                }
                let db = 10*log10(max(energy/65536,1e-10))
                let amplitude = Float(min(1,max(0,(db+68)/64)))
                smooth[band] = max(amplitude,smooth[band]*0.77)
            }
            frames.append(smooth)
            if frames.count == 3*measurements, !cancelled() {
                preview?(Self(start:start,frames:frames))
            }
        }
        return Self(start:start,frames:frames)
    }
}

// Decode only a short window around playback. A single serial worker bounds
// CPU/pipe use during fast seeking. Never launch through a shell.
final class SpectrumReader: @unchecked Sendable {
    private static let worker = DispatchQueue(label:"com.dao.spectrum",qos:.utility)
    private let lock = NSLock()
    private var process: Process?
    private var stopped = false

    private var cancelled: Bool {
        lock.lock(); defer { lock.unlock() }
        return stopped
    }

    func cancel() {
        lock.lock()
        stopped = true
        let child = process
        lock.unlock()
        if let child = child, child.isRunning { child.terminate() }
    }

    func read(path:String,start:Int,preview:@escaping (SpectrumBlock) -> Void,
              done:@escaping (SpectrumBlock?) -> Void) {
        guard let directory = Bundle.main.executableURL?.deletingLastPathComponent() else { done(nil); return }
        Self.worker.async {
            let block = self.decode(executable:directory.appendingPathComponent("ffmpeg"),path:path,start:start) { first in
                DispatchQueue.main.async { if !self.cancelled { preview(first) } }
            }
            DispatchQueue.main.async { if !self.cancelled { done(block) } }
        }
    }

    func decode(executable:URL,path:String,start:Int,preview:((SpectrumBlock) -> Void)? = nil) -> SpectrumBlock? {
        guard !cancelled, start >= 0, path.hasPrefix("/") else { return nil }
        let job = Process(), pipe = Pipe()
        job.executableURL = executable
        job.arguments = ["-v","error","-nostdin","-threads","1","-filter_threads","1","-protocol_whitelist","file,pipe",
                         "-ss",String(start),"-i",path,"-t",String(SpectrumBlock.length),"-map","0:a:0","-vn","-sn",
                         "-ac","1","-ar",String(SpectrumBlock.rate),"-f","s16le","pipe:1"]
        job.standardInput = FileHandle.nullDevice
        job.standardOutput = pipe
        job.standardError = FileHandle.nullDevice
        do { try job.run() } catch { return nil }
        lock.lock()
        process = job
        lock.unlock()
        if cancelled && job.isRunning { job.terminate() }
        DispatchQueue.global(qos:.utility).asyncAfter(deadline:.now()+10) { [weak job] in
            if let job = job, job.isRunning { job.terminate() }
        }
        let data = pipe.fileHandleForReading.readDataToEndOfFile()
        job.waitUntilExit()
        lock.lock()
        process = nil
        lock.unlock()
        guard !cancelled, job.terminationStatus == 0, !data.isEmpty else { return nil }
        return SpectrumBlock.analyze(data,start:start,preview:preview,cancelled:{ self.cancelled })
    }
}
