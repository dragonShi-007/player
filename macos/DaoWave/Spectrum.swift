import Foundation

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
    private static let hop = rate / 20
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

    func levels(at time:Double) -> [Float]? {
        let offset = time-Double(start)
        guard offset >= 0, offset < Double(Self.length) else { return nil }
        let index = Int(offset*20)
        return frames.indices.contains(index) ? frames[index] : nil
    }

    static func analyze(_ pcm:Data,start:Int,cancelled:() -> Bool = { false }) -> Self {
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

    func read(path:String,start:Int,done:@escaping (SpectrumBlock?) -> Void) {
        guard let directory = Bundle.main.executableURL?.deletingLastPathComponent() else { done(nil); return }
        Self.worker.async {
            let block = self.decode(executable:directory.appendingPathComponent("ffmpeg"),path:path,start:start)
            DispatchQueue.main.async { if !self.cancelled { done(block) } }
        }
    }

    func decode(executable:URL,path:String,start:Int) -> SpectrumBlock? {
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
        return SpectrumBlock.analyze(data,start:start,cancelled:{ self.cancelled })
    }
}
