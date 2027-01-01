import Foundation

@main
enum NativeTests {
    static func dialogueTests() throws {
        let row:Object = ["start":1.0,"end":2.0,"text":"Oh!","zh":"","nonSpeech":true]
        let sound = Cue.read(["segments":[row]])[0]
        precondition(sound.nonSpeech && sound.line == "Oh!" && sound.translation.isEmpty)
        var draft = CueDraft(sound)
        draft.to = "2.5"
        let retimed = try CueDraft.validated([draft])[0]
        precondition(retimed.document.flag("nonSpeech"))
        draft.original = "Oh, no!"
        let corrected = try CueDraft.validated([draft])[0]
        precondition(!corrected.document.flag("nonSpeech"))
        var cues = [sound]
        Cue.apply([["id":0,"zh":"哦！"]],translating:true,to:&cues)
        precondition(!cues[0].nonSpeech && cues[0].translation == "哦！")
    }

    static func recordingTests(_ call:(Object) -> Object) throws {
        let inbox = call(["op":"recordings"])
        let dir = URL(fileURLWithPath:inbox.string("directory"),isDirectory:true)
        precondition(inbox["files"] as? [String] == [])
        var take = Recording()
        precondition(take.begin(in:dir) == nil && !take.requestStop())
        take.phase = .preview
        let now = Date()
        let file = take.begin(in:dir,now:now)!
        precondition(take.capturing && take.begin(in:dir) == nil)
        // A quick stop (or quit) before AVFoundation starts writing is deferred.
        precondition(!take.requestStop() && take.phase == .stopping)
        precondition(take.didStart(at:now) && !take.didStart() && !take.requestStop())
        precondition(take.didFinish(success:true) && !take.didFinish(success:true))
        precondition(take.phase == .saving && !take.capturing && !take.recover(file))
        try Data([1,2,3]).write(to:file)
        defer { try? FileManager.default.removeItem(at:file) }
        precondition(call(["op":"recordings"])["files"] as? [String] == [file.lastPathComponent])
        var retry = Recording()
        retry.phase = .recovery
        precondition(retry.recover(file) && retry.file == file && !retry.recover(file))
        var second = Recording()
        second.phase = .preview
        let next = second.begin(in:dir,now:now)!
        precondition(next != file && !second.didStart() && second.phase == .recording)
        precondition(second.requestStop() && !second.requestStop())
        precondition(second.didFinish(success:false) && second.phase == .failed)
        precondition(second.recover(next) && second.phase == .saving)

        // A busy playback queue must not block the recording writer. Use a
        // rejected name so this test needs neither a camera nor a decoder.
        let resume = DispatchSemaphore(value:0)
        Bridge.worker.async { resume.wait() }
        defer { resume.signal() }
        var response:Object?
        Bridge.send(["op":"saveRecording","name":"invalid.mov"]) { response = $0 }
        let deadline = Date().addingTimeInterval(5)
        while response == nil && Date() < deadline {
            RunLoop.current.run(until:Date().addingTimeInterval(0.01))
        }
        precondition(response?.string("error") == "录像文件名无效")
    }

    static func playbackLayoutTests() {
        let libraries: [(SectionID,String)] = [(.video,"video"),(.music,"music"),(.vault,"vault")]
        for (section,kind) in libraries {
            let focused = LibraryLayout.expanded.opening(kind,in:section,continuing:false)
            precondition(focused == .compact)
            precondition(focused.opening(kind,in:section,continuing:true) == .compact)
            // After the user reopens the list, next/previous and renderer
            // fallback should leave that list alone.
            precondition(LibraryLayout.expanded.opening(kind,in:section,continuing:true) == .expanded)
            precondition(!LibraryLayout.matches(nil,in:section))
            for other in SectionID.allCases where other != section {
                precondition(focused.opening(kind,in:other,continuing:true) == .expanded)
                precondition(focused.opening(kind,in:other,continuing:false) == .expanded)
            }
        }
    }

    static func main() throws {
        try dialogueTests()
        playbackLayoutTests()
        try alignmentTests()
        let gate = LatestRequest()
        let stale = gate.issue(), last = gate.issue()
        precondition(!gate.current(stale) && gate.current(last))
        gate.invalidate()
        precondition(!gate.current(last))
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at:dir, withIntermediateDirectories:true)
        defer { try? FileManager.default.removeItem(at:dir) }
        try studyTransport(in:dir)
        try VaultCredentialTests.run(in:dir)
        func call(_ request:Object) -> Object {
            let result = Bridge.call(request)
            precondition(result["error"] == nil, result.string("error"))
            return result["value"] as? Object ?? [:]
        }
        _ = call(["op":"init","data":dir.appendingPathComponent("数据").path])
        try recordingTests(call)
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
        try backup(in:dir,track:path)
        libraryCaches()
        largeLibrary()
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
        // Credential binding is a public header digest. It is not an unlock
        // token and cannot be reused with the wrong password or vault.
        let binding = call(["op":"vaultInfo"]).string("binding")
        precondition(binding.count == 64)
        let current = dao_revoke()
        var unlock:Object = ["op":"unlock","epoch":current,"password":"test-privacy-library","binding":"different"]
        precondition(Bridge.call(unlock)["error"] != nil)
        unlock["binding"] = binding
        unlock["password"] = "wrong-password"
        precondition(Bridge.call(unlock)["error"] != nil)
        unlock["password"] = "test-privacy-library"
        _ = call(unlock)
        _ = dao_revoke()
        _ = call(["op":"lock"])
        precondition(Bridge.call(unlock)["error"] != nil)
        let cues = Cue.read(["segments":[
            ["start":0,"end":2.5,"text":"中文","zh":"中文"],
            ["start":3,"end":5,"text":"Hello","zh":"你好"]
        ]])
        precondition(Cue.current(cues,at:1) == "中文")
        precondition(Cue.matching(cues,query:" HELLO ") == [1])
        precondition(Cue.matching(cues,query:"你好") == [1])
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
        let bilingual = Cue(start:0,end:1,line:"中文\nText")
        precondition(bilingual.original == "Text" && bilingual.translation == "中文")
        let wrapped = Cue(start:0,end:1,line:"First line\nSecond line")
        precondition(wrapped.translation.isEmpty && wrapped.original.contains("Second line"))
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
        let knownFile = scanRoot.appendingPathComponent("库/视频.MKV")
        let album = scanRoot.appendingPathComponent("子目录")
        let audioFiles = ["2.flac","1.MP3"].map { album.appendingPathComponent($0) }
        for file in audioFiles { try Data([0]).write(to:file) }
        let finder = FinderMedia.scan([scanRoot,link,album,audioFiles[0],knownFile,
            URL(string:"https://example.org/skip.mp4")!,URL(string:"file://remote/file.mp3")!],
            excluding:[scanRoot.appendingPathComponent("库").path],
            known:[knownFile.resolvingSymlinksInPath().path:"movie"])
        precondition(finder.existing == ["movie"] && finder.video.count == 1 && finder.count == 4)
        precondition(finder.music.map(\.lastPathComponent) == ["1.MP3","2.flac"])
        precondition(VideoFiles.scan(album,excluding:[]).count == 1)
        let submitted = call(["op":"linkBatch","files":finder.music.map(\.path) + [audioFiles[0].path]])
        precondition(submitted.rows("tracks").map { $0.string("name") } == ["1.MP3","2.flac"])
        precondition(call(["op":"library"]).rows("music").count == 3)
        var summary = TaskSummary()
        summary.record(from:[:],to:["serial":1,"cancelled":1])
        precondition(summary.body == nil)
        let largeBatch:Object = ["completed":42,"failed":1,"title":"Secret file name","detail":"Path"]
        summary.record(from:["completed":1],to:largeBatch)
        summary.record(from:largeBatch,to:largeBatch)
        precondition(summary.body == "41 项已完成，1 项失败")
        let secret = Media(kind:"vault",row:["title":"Secret"])
        let publicVideo = Media(kind:"video",row:[:])
        for action in DesktopAction.allCases where action != .restore {
            precondition(!action.allowed(secret,section:.vault,blocked:false))
            precondition(!action.allowed(publicVideo,section:.vault,blocked:false))
            precondition(!action.allowed(secret,section:.music,blocked:false))
            precondition(!action.allowed(publicVideo,section:.video,blocked:true))
            precondition(action.allowed(publicVideo,section:.video,blocked:false))
        }
        precondition(DesktopAction.restore.allowed(nil,section:.vault,blocked:true))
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
        try playbackPreferences()
        try listening(in:dir)
        try music(in:dir)
        try karaoke()
        spectrum()
        _ = call(["op":"quit"])
        print("Swift / Rust native bridge tests passed")
    }

    private static func backup(in dir:URL,track:String) throws {
        func checked(_ request:Object) -> Object {
            let result = Bridge.call(request)
            precondition(result["error"] == nil,result.string("error"))
            return result["value"] as? Object ?? [:]
        }
        let songs = checked(["op":"musicLibrary"])
        precondition(songs.rows("music").count == 1 && songs["videos"] == nil)
        precondition(checked(["op":"videoLibrary"])["music"] == nil)
        let root = dir.appendingPathComponent("数据")
        let store = PicksStore(directory:root)
        var picks = MusicPicks()
        let song = Media(kind:"music",row:["path":track,"title":"test"])
        picks.toggle(song)
        picks.heard(song)
        store.save(picks) { preconditionFailure() }
        store.finish()
        let journal = ListeningJournal(directory:root)
        journal.update(song,artist:"A",playing:true,position:0,speed:1,time:0)
        journal.update(song,artist:"A",playing:true,position:1,speed:1,time:1)
        journal.finish()
        let report = checked(["op":"inspectData"])
        precondition(report.number("records") > 0)
        let zip = dir.appendingPathComponent("Native.zip").path
        var playback = PlaybackOptions()
        playback.musicOrder = .repeatList
        playback.systemControls = false
        playback.countMusic = false
        var ai = RecognitionOptions()
        ai.music = "ja"
        let prefs = try BackupSettings(playback:playback,recognition:ai).document()
        let saved = checked(["op":"exportData","path":zip,"preferences":prefs])
        precondition(saved.number("count") == 3 && saved.number("bytes") > 0)
        let request:Object = ["op":"prepareRestore","path":zip,"replace":false]
        let first = checked(request)
        precondition(first.number("skipped") == 3 && first.number("count") == 0)
        let decoded = try BackupSettings.decode(first["preferences"] as! Object,keeping:PlaybackOptions())
        precondition(decoded?.playback.musicOrder == .repeatList && decoded?.recognition.music == "ja")
        precondition(decoded?.playback.countMusic == true && decoded?.playback.systemControls == true)
        precondition(Bridge.call(["op":"cleanData"])["error"] != nil)
        _ = checked(["op":"finishRestore","token":first.string("token"),"confirm":false])
        precondition(Bridge.call(["op":"finishRestore","token":first.string("token"),"confirm":true])["error"] != nil)
        try FileManager.default.removeItem(at:root.appendingPathComponent("music/picks-v1.json"))
        let plan = checked(request)
        precondition(plan.number("count") == 1 && plan.number("skipped") == 2)
        precondition(store.load().favorites.isEmpty)
        _ = checked(["op":"finishRestore","token":plan.string("token"),"confirm":true])
        precondition(store.load().favorites == [track])
        playback.equalizer.bands = [0]
        let bad = try BackupSettings(playback:playback,recognition:ai).document()
        do {
            _ = try BackupSettings.decode(bad,keeping:PlaybackOptions())
            preconditionFailure("invalid equalizer was accepted")
        } catch {}
    }

    private static func libraryCaches() {
        let cache = PosterCache()
        let a = Media(kind:"video",row:["id":"item","fileSignature":"before"])
        let b = Media(kind:"video",row:["id":"item","fileSignature":"after"])
        let key = PosterCache.key(a,large:false)!
        precondition(PosterCache.key(a,large:true) != key && PosterCache.key(b,large:false) != key)
        precondition(PosterCache.key(Media(kind:"vault",row:a.row),large:false) == nil)
        precondition(PosterCache.key(Media(kind:"video",row:["missing":true,"fileSignature":"x"]),large:false) == nil)
        let start = cache.generation()
        let image = Data([1,2,3])
        precondition(cache.load(key,generation:start) { image } == image)
        precondition(cache.load(key,generation:start) { preconditionFailure("repeated work") } == image)
        precondition(cache.load("late",generation:start) { cache.clear(); return image } == nil)
        precondition(cache.load(key,generation:start) { preconditionFailure("stale request") } == nil)
        precondition(cache.load(key,generation:cache.generation()) { Data([4]) } == Data([4]))
        let library = MusicGroups()
        let song = Media(kind:"music",row:["path":"file","artist":"测试"])
        let artists = library.groups(.artists,tracks:[song],lists:[])
        precondition(artists.count == 1 && library.selected(artists[0].id)?.tracks.count == 1)
        precondition(library.categories(matching:"测试").count == 1)
        precondition(library.categories(matching:"Other").isEmpty)
        precondition(library.categories(matching:"").count == 1)
        let changed = Media(kind:"music",row:["path":"file2","title":"Other","artist":"Second"])
        _ = library.groups(.albums,tracks:[changed],lists:[])
        precondition(library.categories(matching:"Other").first?.tracks.first?.id == "file2")
        precondition(library.selected(artists[0].id) == nil)
        library.clear()
        precondition(library.categories(matching:"Other").isEmpty)
        precondition(library.groups(.artists,tracks:[],lists:[]).isEmpty)
        let missing = Media(kind:"music",row:["path":"gone","title":"测试","missing":true])
        let songs = [missing,song]
        let page = library.visible(songs,mode:.all,group:nil,search:"测试")
        precondition(page.entries.map(\.id) == ["gone","file"] && page.entries.last?.index == 1)
        precondition(page.playable.map(\.id) == ["file"])
        precondition(library.visible(songs,mode:.all,group:nil,search:"none").entries.isEmpty)
        library.clear()
        precondition(library.visible([song],mode:.all,group:nil,search:"测试").entries.count == 1)
        let group = MusicGroup(id:.init(name:"收藏",detail:""),tracks:songs)
        precondition(library.smart(year:2026,now:0) { [group] }.count == 1)
        precondition(library.smart(year:2026,now:10) { fatalError("recomputed smart groups") }.count == 1)
        precondition(library.smart(year:2026,now:16) { [] }.isEmpty)
        library.picksChanged()
        precondition(library.smart(year:2026,now:17) { [group] }.count == 1)
    }

    private static func largeLibrary() {
        var raw = [Object]()
        for i in 0..<10000 {
            let organization:Object = ["folder":"A\(i%5)","favorite":i%2==0,"tags":["tag\(i%10)"]]
            raw.append(["id":String(i),"title":"片段 \(i)","bytes":100,"organization":organization,
                        "deletedAt":i%20 == 0 ? 1 : 0])
        }
        let snapshot = LibrarySnapshot(["videos":raw])
        precondition(snapshot.videos.count == 9500 && snapshot.trash.count == 500 && snapshot.music == nil)
        let music = MusicGroups()
        let songs = (0..<10000).map { Media(kind:"music",row:["path":"\($0)","artist":"artist \($0%10)"]) }
        func matches() -> MusicGroups.Page {
            music.visible(songs,mode:.all,group:nil,search:"artist 5")
        }
        let first = matches()
        precondition(first.entries.count == 1000 && first.playable.count == 1000)
        precondition(first.entries[1].index == 1 && first.entries[1].id == "15")
        let musicStart = ProcessInfo.processInfo.systemUptime
        for _ in 0..<1000 { precondition(matches().entries.count == 1000) }
        print(String(format:"10000 tracks, 1000 cached searches %.2f ms",
                     (ProcessInfo.processInfo.systemUptime-musicStart)*1000))
        _ = music.groups(.artists,tracks:songs,lists:[])
        let categoryStart = ProcessInfo.processInfo.systemUptime
        precondition(music.categories(matching:"not-present").isEmpty)
        let firstSearch = ProcessInfo.processInfo.systemUptime
        for _ in 0..<1000 { precondition(music.categories(matching:"not-present").isEmpty) }
        print(String(format:"10000 tracks: artist search %.2f ms, 1000 cached lookups %.2f ms",
                     (firstSearch-categoryStart)*1000,(ProcessInfo.processInfo.systemUptime-firstSearch)*1000))
        let listing = VideoListing()
        func page() -> VideoListing.Page {
            listing.visible(snapshot.videos,trash:snapshot.trash,filter:"收藏",folder:"A2",search:" TAG2 ")
        }
        let start = ProcessInfo.processInfo.systemUptime
        let result = page()
        let filtered = ProcessInfo.processInfo.systemUptime
        precondition(result.items.count == 1000 && result.bytes == 100000 && result.folders.count == 5)
        for _ in 0..<1000 { precondition(page().items.count == 1000) }
        let reused = ProcessInfo.processInfo.systemUptime
        print(String(format:"10000 rows: filter %.2f ms; 1000 cached lookups %.2f ms",
                     (filtered-start)*1000,(reused-filtered)*1000))
        let trash = listing.visible(snapshot.videos,trash:snapshot.trash,filter:"回收站",folder:"A2",search:"")
        precondition(trash.items.count == 500)
        listing.clear()
        precondition(listing.visible([],trash:[],filter:"回收站",folder:"A2",search:"").items.isEmpty)
    }

    private static func music(in dir:URL) throws {
        let a = Media(kind:"music",row:["path":"a","title":"A","artist":"One"])
        let b = Media(kind:"music",row:["path":"b","title":"B","artist":"Two"])
        let c = Media(kind:"music",row:["path":"c","title":"C"])
        let d = Media(kind:"music",row:["path":"d","title":"D"])
        let secret = Media(kind:"vault",row:["id":"secret"])
        let source = [a,b,c]
        var rows = QueueEdit.next(a).apply(to:source,current:b.id)!
        precondition(rows.map(\.id) == ["b","a","c"])
        rows = QueueEdit.append(d).apply(to:rows,current:b.id)!
        precondition(rows.map(\.id) == ["b","a","c","d"])
        rows = QueueEdit.move("d",onto:"a").apply(to:rows,current:b.id)!
        precondition(rows.map(\.id) == ["b","d","a","c"])
        rows = QueueEdit.move("d",onto:"c").apply(to:rows,current:b.id)!
        precondition(rows.map(\.id) == ["b","a","c","d"])
        rows = QueueEdit.remove("a").apply(to:rows,current:b.id)!
        precondition(rows.map(\.id) == ["b","c","d"])
        precondition(QueueEdit.trim.apply(to:rows,current:"b")!.map(\.id) == ["b"])
        precondition(QueueEdit.remove("b").apply(to:rows,current:"b") == nil)
        precondition(QueueEdit.next(secret).apply(to:rows,current:"b") == nil)
        precondition(QueueEdit.next(a).apply(to:[secret],current:"secret") == nil)
        precondition(source.map(\.id) == ["a","b","c"])

        let store = PicksStore(directory:dir)
        var picks = store.load()
        picks.toggle(a)
        picks.toggle(secret)
        picks.heard(a)
        picks.heard(b)
        picks.heard(a)
        picks.heard(secret)
        var year = ListeningYear()
        year.songs[ListeningSong(title:"B",artist:"Two")] = 3
        let groups = picks.groups(source,year:year)
        precondition(groups.map { $0.tracks.map(\.id) } == [["a"],["a","b"],["b"],["c","b","a"],[]])
        var meter = PlayCounter()
        precondition(!meter.record(seconds:29,duration:200))
        precondition(meter.record(seconds:1,duration:200))
        precondition(!meter.record(seconds:100,duration:200))
        meter = PlayCounter()
        precondition(meter.record(seconds:4,duration:8))
        var tags = SongTags(a)
        tags.title = "新歌名"
        let art = UUID()
        var tone = Equalizer()
        tone.bands = Equalizer.presets[1].bands
        picks.edit("a") { $0 = SongProfile(tags:tags,cover:art,equalizer:tone,delay:0.4,plays:2) }
        picks.edit("c") { $0.plays = 4 }
        precondition(picks.groups(source,year:year).last!.tracks.map(\.id) == ["c","a"])
        precondition(picks.decorated(a,in:dir).title == "新歌名" && picks.decorated(a,in:dir).row.string("customArt").hasSuffix(".jpg"))
        picks.remap("a",to:"z")
        precondition(picks.recent == ["z","b"] && picks.favorites == ["z"] && picks.profile("z").delay == 0.4)
        precondition(picks.profile("a") == SongProfile())
        picks.remap("z",to:"a")
        picks.remap("c",to:nil)
        precondition(picks.profile("c") == SongProfile())
        let quality = SongQuality(rate:96000,bits:24,bitrate:1200000)
        precondition(quality.label(["audio":"flac"]) == "FLAC · 96 kHz · 24 bit · ≈1200 kbps")
        precondition(!SongQuality().label(["audio":"aac"]).contains("bit"))
        let flac = dir.appendingPathComponent("recording.flac")
        var header = Data([0x66,0x4c,0x61,0x43,0x80,0,0,34])
        header.append(Data(repeating:0,count:10))
        header.append(contentsOf:[0x17,0x70,0x03,0x70])
        header.append(Data(repeating:0,count:20))
        try header.write(to:flac)
        let inspected = SongQuality.read(path:flac.path,duration:1)
        precondition(inspected.rate == 96000 && inspected.bits == 24)
        try Data("fLaC".utf8).write(to:flac)
        precondition(SongQuality.read(path:flac.path,duration:1).bits == 0)
        precondition(SongQuality.read(path:"https://example.invalid/song",duration:3).bits == 0)
        for i in 0..<110 { picks.heard(Media(kind:"music",row:["path":String(i)])) }
        precondition(picks.recent.count == 100 && picks.recent.last == "10")
        store.save(picks) { preconditionFailure() }
        picks.clearHistory()
        store.save(picks) { preconditionFailure() }
        store.finish()
        let saved = store.load()
        precondition(saved.recent.isEmpty && saved.favorites == ["a"])
        precondition(saved.profile("a") == SongProfile(tags:tags,cover:art,equalizer:tone,delay:0.4))
        let file = dir.appendingPathComponent("music/picks-v1.json")
        try Data(#"{"favorites":["a"],"recent":[]}"#.utf8).write(to:file)
        let legacy = PicksStore(directory:dir)
        precondition(legacy.load().favorites == ["a"] && !legacy.readFailed)
        try Data(#"{"favorites":[],"recent":[],"profiles":{"a":{"delay":12}}}"#.utf8).write(to:file)
        let invalid = PicksStore(directory:dir)
        precondition(invalid.load().favorites.isEmpty && invalid.readFailed)
        try Data([1]).write(to:file)
        let corrupt = PicksStore(directory:dir)
        precondition(corrupt.load().recent.isEmpty && corrupt.readFailed)
    }

    private static func karaoke() throws {
        let lrc = "[offset:100]\n[00:01.00]<00:01.00>Go <00:01.80>now<00:02.50>\n[00:01.00]出发\n[00:04.00]尾声"
        let cues = Cue.sidecar(lrc)
        precondition(cues.count == 2 && cues[0].line == "Go now\n出发")
        let first = cues[0]
        precondition(first.start == 0.9 && first.end == 2.4 && first.words.count == 2)
        precondition(Cue.display(cues,at:2.5) == nil)
        precondition(Cue.read(["segments":[first.document]])[0].words == first.words)
        var draft = CueDraft(first)
        draft.translation = "现在出发"
        let same = try CueDraft.validated([draft])
        precondition(same[0].words == first.words)
        draft.to = "2.45"
        let changed = try CueDraft.validated([draft])
        precondition(changed[0].words.isEmpty)
        let tokens:[Object] = [["start":1,"end":1.3,"text":"好"],["start":2,"end":3,"text":"好"]]
        let line = "🌊好 好"
        let beats = WordBeat.read(tokens,in:line,from:0,to:4)
        precondition(beats.map(\.upper) == [2,4])
        precondition(WordBeat.prefix(in:line,beats:beats,start:0,end:4,time:1.9) == 2)
        // Desktop lyrics may show just the first line of a multiline cue.
        precondition(WordBeat.prefix(in:"🌊",beats:beats,start:0,end:4,time:1.9) == 1)
        precondition(WordBeat.prefix(in:line,beats:beats,start:0,end:4,time:2.1) == 4)
        precondition(WordBeat.prefix(in:"ABCD",beats:[],start:0,end:4,time:2.1) == 3)
        precondition(WordBeat.read(tokens,in:"不同文字",from:0,to:4).isEmpty)
        var live = [first]
        Cue.apply([["id":1,"text":"Two","start":4,"end":5],["id":0,"zh":"一"],
                   ["id":2,"text":"Three","start":5,"end":6],["id":1,"zh":"二"]],
                  translating:false,to:&live)
        precondition(live.count == 3 && live[0].original == first.original && live[0].translation == "一")
        precondition(live[1].translation == "二" && live[2].original == "Three")
        Cue.apply([["id":0,"zh":"开始"]],translating:true,to:&live)
        precondition(live[0].words == first.words && live[0].translation == "开始")
    }

    private static func spectrum() {
        var clock = PlaybackClock()
        clock.sample(1,rate:1,at:10)
        let before = clock.estimate(at:10.2)
        clock.sample(1.16,rate:1,at:10.2)
        precondition(abs(clock.estimate(at:10.2)-before) < 1e-8 && clock.position == 1.16)
        precondition(abs(clock.estimate(at:10.36)-1.32) < 1e-8)
        clock.sample(8,rate:1,at:10.4)
        precondition(clock.estimate(at:10.4) == 8 && clock.estimate(at:20) == 8.5)
        clock.sample(2,rate:0,at:21)
        precondition(clock.estimate(at:22) == 2)
        clock.sample(5,rate:2,at:23)
        precondition(clock.estimate(at:23.25) == 5.5)
        let zero = [Float](repeating:0,count:SpectrumBlock.bands)
        let full = [Float](repeating:1,count:SpectrumBlock.bands)
        let pulse = SpectrumBlock(start:13,frames:[zero,full,zero])
        precondition(pulse.levels(at:12.99) == nil && pulse.levels(at:13.16) == nil)
        for frame in 0...6 {
            let time = 13 + Double(frame)/60
            let level = pulse.levels(at:time)![0]
            precondition(abs(level - Float(min(frame,6-frame))/3) < 0.0001)
        }
        precondition(SpectrumBlock.window(at:12.9,current:0) == 0)
        precondition(SpectrumBlock.window(at:13,current:0) == 12)
        precondition(SpectrumBlock.window(at:10.7,current:12) == 9)
        precondition(SpectrumBlock.window(at:97.4,current:0) == 96)
        var partial: SpectrumBlock?
        let finished = SpectrumBlock.analyze(Data(count:SpectrumBlock.rate*8),start:3,preview:{ partial = $0 })
        precondition(partial?.frames.count == 60 && finished.frames.count == 80)
        precondition(partial?.levels(at:4.6) == finished.levels(at:4.6))
        let ring = SpectrumRing.spokes
        precondition(ring.count == 180)
        var peak = [Float](repeating:0,count:SpectrumBlock.bands)
        peak[0] = 1
        precondition(ring[0].level(peak) == 1 && ring[90].level(peak) == 0)
        // The last spoke blends into the first instead of leaving a seam.
        precondition(ring[179].level(peak) > 0 && abs(ring[179].level(peak) - ring[1].level(peak)) < 1e-6)
        precondition(SpectrumRing.innerFraction > SpectrumRing.discFraction)
        for spoke in ring {
            let point = spoke.point(160)
            precondition(abs(hypot(point.x,point.y) - 160) < 1e-6)
            precondition(spoke.level(nil) == 0 && spoke.level([]) == 0)
        }
        func strongest(_ hz:Double) -> Int {
            let samples = (0..<8000).map { i in
                Int16(9000*sin(2 * Double.pi * hz * Double(i) / 16000)).littleEndian
            }
            let frame = SpectrumBlock.analyze(samples.withUnsafeBytes { Data($0) },start:13)
            precondition(frame.levels(at:12) == nil && frame.levels(at:14) == nil)
            let result = frame.levels(at:13.2)!
            precondition(result.allSatisfy { (0...1).contains($0) } && result.max()! > 0.65)
            return result.firstIndex(of:result.max()!)!
        }
        precondition(strongest(125) < strongest(3000))
        let odd = Data([1,0,0,255]).dropFirst()
        precondition(SpectrumBlock.analyze(odd,start:0).frames[0].allSatisfy { $0 == 0 })
        let quiet = SpectrumBlock.analyze(Data(count:3200),start:0)
        precondition(quiet.frames.count == 2 && quiet.frames[0].allSatisfy { $0 == 0 })
        let env = ProcessInfo.processInfo.environment
        if let ffmpeg = env["DAOWAVE_FFMPEG"], let path = env["DAOWAVE_GAIN_SAMPLE"] {
            let reader = SpectrumReader()
            let tool = URL(fileURLWithPath:ffmpeg)
            let sample = reader.decode(executable:tool,path:path,start:0)!
            precondition(sample.frames.count > 10 && sample.frames[3].max()! > 0)
            reader.cancel()
            precondition(reader.decode(executable:tool,path:path,start:0) == nil)
        }
    }

    private static func playbackPreferences() throws {
        for fps in [24,30,60] {
            var schedule = FrameSchedule()
            var submissions = 0
            for tick in 0..<600 {
                if schedule.take(UInt64(tick*fps/60),at:Double(tick)/60,force:false,paused:false,fps:Double(fps)) {
                    submissions += 1
                }
            }
            precondition(submissions == fps*10)
        }
        var schedule = FrameSchedule()
        precondition(schedule.take(1,at:1,force:true,paused:true,fps:24))
        precondition(!schedule.take(2,at:2,force:false,paused:true,fps:24))
        precondition(schedule.take(2,at:2,force:false,paused:false,fps:24))
        precondition(!schedule.take(3,at:2.01,force:false,paused:false,fps:24,minimumInterval:1.0/30))
        precondition(schedule.take(3,at:2.04,force:false,paused:false,fps:24,minimumInterval:1.0/30))
        precondition(!schedule.take(3,at:2.05,force:false,paused:false,fps:24))
        precondition(schedule.take(3,at:2.35,force:false,paused:false,fps:24))
        precondition(schedule.take(3,at:2.36,force:true,paused:true,fps:24))

        // Unknown, high-rate or double-speed content must not wait for a
        // notification that arrives just after the display timer fires.
        for rate in [0.0,50.0,59.94,30.0*2] {
            precondition(schedule.take(3,at:2.37,force:false,paused:false,fps:rate))
        }

        // A status poll from before a key press can arrive before the seek
        // command, and the seek reply itself may still refer to the old frame.
        let previous: Object = ["time":0.0,"paused":true,"seeking":false]
        let stale: Object = ["time":0.0,"paused":true,"seeking":true]
        var seek = VideoSeek(15)
        precondition(!seek.settled(previous,at:100))
        seek.submitted(at:101)
        precondition(!seek.settled(stale,at:101.2) && seek.target == 15)
        precondition(!seek.settled(previous,at:101.2))
        precondition(seek.settled(previous,at:102))
        precondition(seek.settled(["time":15.0,"paused":true,"seeking":false],at:101.4))
        precondition(seek.settled(stale,at:107))

        let name = "DaoWave-tests-" + UUID().uuidString
        let defaults = UserDefaults(suiteName:name)!
        defer { defaults.removePersistentDomain(forName:name) }
        var ai = RecognitionOptions()
        ai.music = "ja"
        ai.save(defaults)
        precondition(RecognitionOptions.load(defaults).allowParallel)
        precondition(RecognitionOptions.load(defaults).filterVideoSounds)
        ai.allowParallel = false
        ai.cpu = true
        ai.vocals = true
        ai.save(defaults)
        let options = RecognitionOptions.load(defaults)
        let musicJob = options.request("generate",token:"song",song:true)
        let videoJob = options.request("generate",token:"film",song:false)
        precondition(videoJob.flag("soundFilter") && !musicJob.flag("soundFilter"))
        precondition(!options.request("retry",token:"film",song:false).flag("soundFilter"))
        ai.filterVideoSounds = false
        ai.save(defaults)
        precondition(!RecognitionOptions.load(defaults).request("generate",token:"film",song:false).flag("soundFilter"))
        precondition(!options.allowParallel && musicJob["parallel"] as? Bool == false && videoJob["parallel"] as? Bool == false)
        precondition(musicJob.flag("cpu") && musicJob.flag("vocals") && musicJob.string("language") == "ja")
        precondition(!videoJob.flag("vocals") && videoJob.string("language") == "mixed")
        var live = [Cue]()
        let incoming = [["id":0,"start":0,"end":2,"text":"Preview"] as Object]
        Cue.apply(incoming,translating:false,to:&live)
        Cue.apply(incoming,translating:false,to:&live)
        precondition(live.count == 1 && live[0].line == "Preview")
        Cue.apply([["id":0,"zh":"预览"]],translating:true,to:&live)
        precondition(live[0].line == "Preview\n预览" && live[0].end == 2)

        var prefs = PlaybackOptions()
        prefs.equalizer.bands = Equalizer.presets[1].bands
        prefs.videoSpeed = 1.5
        prefs.musicOrder = .shuffled
        prefs.save(defaults)
        let saved = PlaybackOptions.load(defaults)
        precondition(saved.videoSpeed == 1.5 && saved.musicOrder == .shuffled && saved.equalizer.name == "人声")
        // The version before playback transitions never wrote a mixing field.
        precondition(saved.mix.transition == .gapless && saved.mix.normalization == .off)
        prefs.mix.transition = .fade
        prefs.mix.normalization = .full
        prefs.mix.seconds = 7
        prefs.save(defaults)
        let updated = PlaybackOptions.load(defaults)
        precondition(updated.mix == prefs.mix && updated.equalizer == prefs.equalizer)
        let plan = updated.mix.plan(token:"current",next:"second",suspended:false)
        precondition(plan.string("next") == "second" && plan.string("normalization") == "full")
        precondition(plan.number("seconds") == 7 && plan.string("transition") == "fade")
        let suspended = updated.mix.plan(token:"current",next:"second",suspended:true)
        precondition(suspended["next"] == nil && suspended.string("transition") == "off")
        precondition(suspended.string("normalization") == "full")
        prefs.mix.seconds = 60
        prefs.equalizer.bands = [33.0]
        prefs.videoSpeed = 7.0
        prefs.save(defaults)
        let safe = PlaybackOptions.load(defaults)
        precondition(safe.videoSpeed == 1 && safe.equalizer == Equalizer() && safe.mix.seconds == 3)
        precondition(MusicOrder.repeatOne.nextIndex(current:1,count:3,delta:1,automatic:true) == 1)
        precondition(MusicOrder.repeatOne.nextIndex(current:1,count:3,delta:1,automatic:false) == 2)
        precondition(MusicOrder.repeatList.nextIndex(current:0,count:3,delta:-1,automatic:false) == 2)
        precondition(MusicOrder.sequential.nextIndex(current:2,count:3,delta:1,automatic:true) == nil)
        let a = Media(kind:"video",row:["organization":["kind":"series","folder":"春"]])
        let b = Media(kind:"video",row:["organization":["kind":"series","folder":"冬"]])
        precondition(VideoOrder.group.permits(a,a) && !VideoOrder.group.permits(a,b))
        precondition(!VideoOrder.off.permits(a,b) && VideoOrder.all.permits(a,b))
    }

    private static func listening(in dir:URL) throws {
        var meter = ListeningMeter()
        func tick(_ time:Double,_ position:Double,_ id:String = "song",_ playing:Bool = true) -> Double {
            meter.sample(id:id,time:time,position:position,speed:2,playing:playing)
        }
        precondition(tick(0,0) == 0 && tick(1,2) == 1)
        precondition(tick(2,150) == 0 && tick(3,150) == 0)
        precondition(tick(4,152,"other") == 0 && tick(5,154,"other",false) == 1)
        precondition(tick(6,156,"other") == 0 && tick(26,196,"other") == 0)
        meter.reset()
        precondition(tick(0,0) == 0 && tick(0.25,0.25) == 0.125 && tick(0.5,1) == 0.375)
        var history = ListeningHistory()
        var calendar = Calendar(identifier:.gregorian)
        calendar.timeZone = TimeZone(secondsFromGMT:8*3600)!
        let midnight = calendar.date(from:DateComponents(year:2026,month:1,day:1))!
        let song = ListeningSong(title:"Test",artist:"Artist")
        history.add(3,song:song,ending:midnight.addingTimeInterval(2),calendar:calendar)
        precondition(history.years[2025]?.days["2025-12-31"] == 1)
        precondition(history.years[2026]?.days["2026-01-01"] == 2)
        history.add(2,song:ListeningSong(title:"Test B",artist:"Artist"),ending:midnight.addingTimeInterval(4),calendar:calendar)
        precondition(history.years[2026]?.artists["Artist"] == 4)
        let journal = ListeningJournal(directory:dir)
        for kind in ["vault","video","music"] {
            let item = Media(kind:kind,row:["id":"sensitive-ID","path":"/not-recorded","title":kind])
            for i in 0...2 {
                journal.update(item,artist:"Artist",playing:true,position:Double(i),speed:1,now:midnight.addingTimeInterval(Double(i)),time:Double(i))
            }
        }
        journal.finish()
        let reopened = ListeningJournal(directory:dir)
        let songs = reopened.history.years.values.flatMap { $0.songs.keys }
        precondition(!reopened.readFailed && songs.allSatisfy { $0.title == "music" } && !songs.isEmpty)
        let stored = try String(contentsOf:dir.appendingPathComponent("music/listening-v1.json"),encoding:.utf8)
        precondition(!stored.contains("sensitive-ID") && !stored.contains("not-recorded"))
        reopened.clear()
        reopened.finish()
        precondition(ListeningJournal(directory:dir).history.years.isEmpty)
    }
}

extension NativeTests {
    static func alignmentTests() throws {
        let rows = (0..<7).map { i in Cue(start:Double(i*60),end:Double(i*60+1),original:"Sentence \(i)!",translation:"译文") }
        let ref = rows.map { row in
            Cue(start:row.start*1.02+3,end:row.end*1.02+3,original:row.original.lowercased(),translation:"")
        }
        let shifted = try SpeechAlignment.align(rows,speech:ref,duration:410)
        precondition(shifted.matches == 7 && abs(shifted.rate-1.02)<0.0001)
        precondition(shifted.rows[0].translation == "译文" && shifted.rows[0].start == 3)
        precondition((try? SpeechAlignment.align(rows,speech:ref,duration:300)) == nil)
        precondition((try? SpeechAlignment.align(rows,speech:ref+ref,duration:410)) == nil)
        let shuffled = ref.reversed().enumerated().map { i,row in
            Cue(start:Double(i*60),end:Double(i*60+1),original:row.original,translation:"")
        }
        precondition((try? SpeechAlignment.align(rows,speech:shuffled,duration:410)) == nil)
    }
}

extension NativeTests {
    static func studyTransport(in dir:URL) throws {
        // Exercise the real Process and pipes without a model or a network.
        let executable = dir.appendingPathComponent("study-check")
        let script = """
        #!/bin/sh
        test "$*" = '--portable --desktop --study --gguf local.gguf' || exit 1
        grep -q 'subtitle-only-on-stdin' || exit 2
        echo '{"done":1,"total":1}'
        echo '{"result":{"meaning":"仅本地"}}'
        """
        try script.write(to:executable,atomically:true,encoding:.utf8)
        try FileManager.default.setAttributes([.posixPermissions:0o700],ofItemAtPath:executable.path)
        let job = StudyTask()
        var output:Object?, progress = ""
        job.start(["program":executable.path,"model":"local.gguf"],mode:"sentence",
                  rows:[Cue(start:0,end:1,original:"subtitle-only-on-stdin",translation:"")],
                  index:0,cpu:true,progress:{ progress = $0 },finish:{ output = $0 })
        let deadline = Date().addingTimeInterval(10)
        while output == nil && Date() < deadline { RunLoop.current.run(until:Date().addingTimeInterval(0.01)) }
        job.cancel()
        precondition(output?.string("meaning") == "仅本地" && progress.contains("1 / 1"))
    }
}
