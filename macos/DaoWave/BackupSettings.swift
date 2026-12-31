import Foundation

// Only portable media preferences, never arbitrary UserDefaults, credentials,
// locations, notification permission or the local tracking policy.
struct BackupSettings: Codable {
    var playback: PlaybackOptions
    let recognition: RecognitionOptions

    func document() throws -> Object {
        let data = try JSONEncoder().encode(self)
        return ["native-v1":try JSONSerialization.jsonObject(with:data)]
    }

    static func decode(_ preferences:Object, keeping local:PlaybackOptions) throws -> Self? {
        guard let document = preferences["native-v1"] else { return nil }
        let bytes = try JSONSerialization.data(withJSONObject:document,options:.fragmentsAllowed)
        var result = try JSONDecoder().decode(Self.self,from:bytes)
        let p = result.playback, r = result.recognition
        guard p.equalizer.valid, (1...8).contains(p.mix.seconds), PlaybackOptions.rates.contains(p.videoSpeed),
              (13...36).contains(p.captionSize), (8...100).contains(p.captionBottom),
              (0...1).contains(p.captionOpacity), [5,10,15,30].contains(p.seekSeconds),
              [r.video,r.music].allSatisfy({ code in RecognitionOptions.languages.contains { $0.0 == code } }),
              ["china","official","auto"].contains(r.mirror) else {
            throw NSError(domain:"DaoWave",code:1,userInfo:[NSLocalizedDescriptionKey:"备份中的播放或识别设置无效"])
        }
        result.playback.countMusic = local.countMusic
        result.playback.systemControls = local.systemControls
        return result
    }
}
