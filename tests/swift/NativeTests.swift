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
        let path = library.rows("music")[0].string("path")
        _ = call(["op":"playlists","action":"create","value":"晨光"])
        _ = call(["op":"playlists","action":"add","name":"晨光","value":path])
        let saved = call(["op":"playlists","action":"list"]).rows("lists").map(SongList.init)
        precondition(saved.count == 1 && saved[0].paths == [path])
        if let audio = ProcessInfo.processInfo.environment["DAOWAVE_TAG_SAMPLE"] {
            let tags = call(["op":"musicTags","path":audio])
            precondition(tags.string("title") == "夜色" && tags.string("artist") == "A")
            precondition(tags.string("albumArtist") == "AB" && tags.string("album") == "Echo")
            precondition(tags.number("disc") == 2 && tags.number("number") == 7)
            let scanner = MusicScanner()
            let local = dir.appendingPathComponent("tagged.mp3")
            try FileManager.default.copyItem(atPath:audio,toPath:local.path)
            let rows = [Media(kind:"music",row:["path":local.path,"title":"filename"])]
            func scan() -> Media {
                var found: Media?
                scanner.scan(rows,directory:dir) { found = $0.first }
                let deadline = Date().addingTimeInterval(8)
                while found == nil && Date() < deadline {
                    _ = RunLoop.current.run(mode:.default,before:Date().addingTimeInterval(0.05))
                }
                return found!
            }
            let tagged = scan()
            precondition(tagged.title == "夜色" && tagged.album == "Echo")
            precondition(FileManager.default.fileExists(atPath:dir.appendingPathComponent("native-tags-v1.json").path))
            try FileManager.default.removeItem(at:local)
            let offline = scan()
            precondition(offline.row.flag("missing") && offline.title == tagged.title)
        }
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
        let duet = Cue.sidecar("[offset:+100]\n[00:01.00]First\n[00:01.00]第一句\n[00:02.00]\n[00:04.00]Second")
        let first = Cue.display(duet,at:1.0)
        precondition(first?.primary == "First" && first?.secondary == "第一句")
        precondition(Cue.display(duet,at:2.0) == nil)
        precondition(Cue.display(lyrics,at:2)?.secondary == "B")
        precondition(Cue.display(lyrics,at:7)?.secondary == "")
        precondition(Cue.display(cues,at:3.5)?.fraction(at:4) == 0.5)
        let srt = Cue.sidecar("1\r\n00:00:00,500 --> 00:00:01,700\r\nHello\r\n你好\r\n")
        precondition(Cue.current(srt,at:0.7) == "Hello\n你好")
        let draft = try CueDraft.validated(cues.map(CueDraft.init))
        precondition(Cue.sidecar(Cue.srt(draft)).map(\.line) == cues.map(\.line))
        precondition(draft[1].document.string("zh") == "你好")
        let multiline = Cue(start:0,end:1,original:"First\nSecond",translation:"双行")
        let roundTrip = Cue.read(["segments":[multiline.document]])
        precondition(roundTrip.first?.original == multiline.original && roundTrip.first?.translation == "双行")
        var invalid = draft.map(CueDraft.init)
        invalid[1].from = "2.4"
        precondition((try? CueDraft.validated(invalid)) == nil)
        invalid[1].from = "nan"
        precondition((try? CueDraft.validated(invalid)) == nil)
        let scanRoot = dir.appendingPathComponent("scan")
        for name in ["库","子目录","DaoWave Private","Player Videos"] {
            let folder = scanRoot.appendingPathComponent(name)
            try FileManager.default.createDirectory(at:folder,withIntermediateDirectories:true)
            try Data([1]).write(to:folder.appendingPathComponent("视频.MKV"))
        }
        let link = scanRoot.appendingPathComponent("link.mp4")
        try FileManager.default.createSymbolicLink(at:link,withDestinationURL:scanRoot.appendingPathComponent("库/视频.MKV"))
        let files = VideoFiles.scan(scanRoot,excluding:[scanRoot.appendingPathComponent("库").path])
        precondition(files.count == 1 && files[0].path.hasSuffix("子目录/视频.MKV"))
        let vtt = Cue.sidecar("WEBVTT\n\n00:01.000 --> 00:03.000 align:start\n字幕")
        precondition(Cue.current(vtt,at:1.25) == "字幕")
        let a = Media(kind:"music",row:["path":"a","artist":"A","albumArtist":"AB","album":"Echo","disc":2,"number":1])
        let b = Media(kind:"music",row:["path":"b","artist":"B","albumArtist":"AB","album":"Echo","disc":1,"number":7])
        let c = Media(kind:"music",row:["path":"c","artist":"C","album":"Echo"])
        precondition(a.isPublic && Media(kind:"video",row:[:]).isPublic)
        precondition(!Media(kind:"vault",row:["title":"Private"]).isPublic)
        precondition(!Media(kind:"unrecognized",row:[:]).isPublic)
        let albums = MusicGroup.groups([a,b,c],view:.albums,lists:[])
        precondition(albums.count == 2 && albums.first { $0.id.detail == "AB" }?.tracks.map(\.id) == ["b","a"])
        precondition(MusicGroup.groups([a,b,c],view:.artists,lists:[]).count == 3)
        let order = SongList(["name":"收藏","paths":["c","gone","a"]])
        let list = MusicGroup.groups([a,b,c],view:.lists,lists:[order])[0]
        precondition(list.tracks.map(\.id) == ["c","a"] && list.unmatched == 1)
        precondition(c.matches("echo") && !a.matches("absent"))
        precondition(clockText(3601) == "1:00:01")
        _ = call(["op":"quit"])
        print("Swift / Rust native bridge tests passed")
    }
}
