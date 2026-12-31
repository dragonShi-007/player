import Foundation

@main
enum NativeTests {
    static func main() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at:dir, withIntermediateDirectories:true)
        defer { try? FileManager.default.removeItem(at:dir) }
        func call(_ request:Object) -> Object {
            let result = Bridge.call(request)
            precondition(result["error"] == nil, result.string("error"))
            return result["value"] as? Object ?? [:]
        }
        _ = call(["op":"init","data":dir.appendingPathComponent("数据").path])
        let empty = call(["op":"library"])
        precondition(empty.rows("videos").isEmpty && empty.rows("music").isEmpty)
        let track = dir.appendingPathComponent("本地 音乐.mp3")
        try Data([1,2,3]).write(to:track)
        _ = call(["op":"link","path":track.path])
        let library = call(["op":"library"])
        precondition(library.rows("music").count == 1)
        precondition(FileManager.default.fileExists(atPath:track.path))
        precondition(!call(["op":"vaultInfo"]).flag("exists"))
        let epoch = dao_revoke()
        _ = call(["op":"unlock","epoch":epoch,"password":"test-privacy-library","setup":true])
        precondition(call(["op":"vault"]).rows("items").isEmpty)
        _ = dao_revoke()
        precondition(Bridge.call(["op":"vault"])["error"] != nil)
        _ = call(["op":"lock"])
        let cues = Cue.read(["segments":[
            ["start":0,"end":2.5,"text":"中文","zh":"中文"],
            ["start":3,"end":5,"text":"Hello","zh":"你好"]
        ]])
        precondition(Cue.current(cues,at:1) == "中文")
        precondition(Cue.current(cues,at:2.5).isEmpty)
        precondition(Cue.current(cues,at:3) == "Hello\n你好")
        let lyrics = Cue.read([:],lyrics:"[00:01.2][00:06.30]A\n[00:03.00]B")
        precondition(Cue.current(lyrics,at:3) == "B")
        precondition(Cue.current(lyrics,at:7) == "A")
        precondition(clockText(3601) == "1:00:01")
        _ = call(["op":"quit"])
        print("Swift / Rust native bridge tests passed")
    }
}
