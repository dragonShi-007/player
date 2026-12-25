import Foundation
import Vision

// Apple's on-device Vision OCR. No network, speech generation, or external model is used.
let arguments = CommandLine.arguments
guard arguments.count == 3, let interval = Double(arguments[1]), let crop = Double(arguments[2]),
      interval >= 0.2 && interval <= 2, crop >= 0.1 && crop <= 1 else {
    fputs("Invalid OCR arguments\n", stderr)
    exit(1)
}

func write(_ value: [String: Any]) throws {
    let data = try JSONSerialization.data(withJSONObject: value)
    FileHandle.standardOutput.write(data)
    FileHandle.standardOutput.write(Data([10]))
}

func readExactly(_ count: Int) -> Data {
    var result = Data()
    while result.count < count {
        let chunk = FileHandle.standardInput.readData(ofLength: count - result.count)
        if chunk.isEmpty { break }
        result.append(chunk)
    }
    return result
}

do {
    let request = VNRecognizeTextRequest()
    request.recognitionLevel = .accurate
    request.recognitionLanguages = ["zh-Hans", "en-US"]
    request.usesLanguageCorrection = true
    // Use CPU processing for command-line sessions.
    request.usesCPUOnly = true
    // Vision coordinates start at the bottom left; crop selects the subtitle area from the bottom.
    request.regionOfInterest = CGRect(x: 0, y: 0, width: 1, height: crop)
    var frame = 0
    while true {
        let header = readExactly(4)
        if header.isEmpty { break }
        guard header.count == 4 else { throw NSError(domain: "OCR frame header", code: 1) }
        let length = header.reduce(0) { ($0 << 8) | Int($1) }
        guard length > 0 && length <= 32 * 1024 * 1024 else { throw NSError(domain: "OCR frame size", code: 1) }
        let data = readExactly(length)
        guard data.count == length else { throw NSError(domain: "OCR incomplete frame", code: 1) }
        try autoreleasepool {
            let handler = VNImageRequestHandler(data: data, options: [:])
            try handler.perform([request])
            let observations = (request.results ?? []).filter { $0.confidence >= 0.35 }.sorted {
                abs($0.boundingBox.midY - $1.boundingBox.midY) > 0.015
                    ? $0.boundingBox.midY > $1.boundingBox.midY : $0.boundingBox.minX < $1.boundingBox.minX
            }
            let lines = observations.compactMap { $0.topCandidates(1).first?.string }
            try write(["time": Double(frame) * interval, "text": lines.joined(separator: "\n")])
        }
        frame += 1
    }
} catch {
    fputs("Local OCR failed: \(error as NSError)\n", stderr)
    exit(1)
}
