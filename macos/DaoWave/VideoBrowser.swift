import AppKit
import SwiftUI

private extension Media {
    var organization: Object { row["organization"] as? Object ?? [:] }
    var tags: [String] { organization["tags"] as? [String] ?? [] }
    var folder: String { organization.string("folder") }
    func change(_ fields:Object) -> Object {
        ["op":"changeVideo","id":id,"signature":row.string("fileSignature"),"change":fields]
    }
}

@MainActor
struct VideoBrowser: View {
    @ObservedObject var player: Player
    @State private var filter = "全部"
    @State private var folder = ""
    @State private var editing: Media?
    @State private var scanning = false
    private var deleted: Bool { filter == "回收站" }
    private var folders: [String] { Set(player.videos.map(\.folder)).filter { !$0.isEmpty }.sorted() }
    private var visible: [Media] {
        let query = player.search.trimmingCharacters(in:.whitespacesAndNewlines)
        return (deleted ? player.trash : player.videos).filter { item in
            if !deleted && !folder.isEmpty && folder != item.folder { return false }
            if !query.isEmpty && !([item.title,item.folder] + item.tags).contains(where:{
                $0.localizedCaseInsensitiveContains(query)
            }) { return false }
            switch filter {
            case "收藏": return item.organization.flag("favorite")
            case "电影": return item.organization.string("kind") == "movie"
            case "剧集": return item.organization.string("kind") == "series"
            case "失效": return item.row.flag("missing")
            default: return true
            }
        }
    }

    var body: some View {
        let rows = visible
        let bytes = rows.reduce(Int64(0)) { $0 + Int64($1.row.number("bytes")) }
        return VStack(alignment:.leading,spacing:12) {
            HStack {
                Picker("分类",selection:$filter) {
                    ForEach(["全部","收藏","电影","剧集","失效","回收站"],id:\.self) { Text($0) }
                }.labelsHidden().frame(width:94)
                if !deleted {
                    Picker("分组",selection:$folder) {
                        Text("全部分组").tag("")
                        ForEach(folders,id:\.self) { Text($0) }
                    }.labelsHidden()
                }
                Spacer(minLength:0)
                Menu {
                    Menu(player.cleanupDays == 0 ? "回收站 · 手动清理" : "回收站 · 保留 \(player.cleanupDays) 天") {
                        Button("仅手动清理") { player.setCleanup(0) }
                        ForEach([7,30,90],id:\.self) { days in
                            Button("保留 \(days) 天") { confirmCleanup(days) }
                        }
                    }
                    Divider()
                    Button("打开当前视频库") { NSWorkspace.shared.open(URL(fileURLWithPath:player.rootPath)) }
                    Button("更改保存位置…") { selectRoot(false) }.disabled(player.task.flag("pending"))
                    Button("恢复默认位置") { selectRoot(true) }.disabled(player.task.flag("pending"))
                } label: { Image(systemName:"folder.badge.gearshape") }.frame(width:48)
            }
            HStack {
                Text("\(rows.count) 部 · " + ByteCountFormatter.string(fromByteCount:bytes,countStyle:.file))
                    .foregroundColor(.secondary)
                Spacer()
                if scanning { ProgressView().controlSize(.small) }
                if !deleted {
                    Button("移入文件夹…") { scan() }.disabled(scanning)
                }
            }.font(.caption)
            if rows.isEmpty {
                Text(deleted ? "回收站为空" : "没有符合条件的视频")
                    .foregroundColor(.secondary).frame(maxWidth:.infinity,maxHeight:.infinity)
            } else {
                ScrollView {
                    LazyVStack(spacing:7) {
                        ForEach(rows) { item in row(item,rows) }
                    }
                }
            }
            Text(player.rootPath).lineLimit(1).truncationMode(.middle)
                .font(.caption).foregroundColor(.secondary).help(player.rootPath)
        }
        .frame(minWidth:260,idealWidth:346,maxWidth:390,maxHeight:.infinity,alignment:.topLeading)
        .onChange(of:folders) { if !$0.contains(folder) { folder = "" } }
        .sheet(item:$editing) { VideoDetails(player:player,item:$0) }
    }

    private func row(_ item:Media,_ rows:[Media]) -> some View {
        let missing = item.row.flag("missing")
        let active = player.playing?.id == item.id
        let duration = item.row.number("duration")
        return HStack(spacing:8) {
            Button {
                if missing { repair(item) }
                else { player.play(item,queue:rows.filter { !$0.row.flag("missing") }) }
            } label: {
                HStack(spacing:10) {
                    ZStack(alignment:.bottomLeading) {
                        VideoPoster(item:item,enabled:!missing && !deleted)
                        if !missing && !deleted {
                            if duration > 0 {
                                Text(clockText(duration)).font(.system(size:10,weight:.semibold,design:.monospaced))
                                    .foregroundColor(.white).padding(3).background(Color.black.opacity(0.7),in:RoundedRectangle(cornerRadius:4))
                                    .padding(6)
                                let progress = min(1,max(0,item.row.number("position")/duration))
                                Capsule().fill(mint).frame(width:CGFloat(progress)*86,height:3)
                                    .padding(.horizontal,6).padding(.bottom,2)
                            }
                            if active {
                                Image(systemName:"play.fill").foregroundColor(mint)
                                    .frame(width:98,height:58).background(Color.black.opacity(0.35),in:RoundedRectangle(cornerRadius:9))
                            }
                        }
                    }
                    VStack(alignment:.leading,spacing:5) {
                        HStack(spacing:4) {
                            if item.organization.flag("favorite") { Image(systemName:"heart.fill").foregroundColor(mint) }
                            Text(item.title).fontWeight(.medium).lineLimit(2)
                        }
                        Text(missing && !deleted ? "文件失效 · 重新定位" : secondary(item))
                            .font(.caption).foregroundColor(missing ? Color.orange : .secondary)
                        if !item.folder.isEmpty || !item.tags.isEmpty {
                            Text(([item.folder]+item.tags).filter { !$0.isEmpty }.joined(separator:" · "))
                                .lineLimit(1).font(.caption).foregroundColor(mint)
                        }
                    }
                    Spacer(minLength:0)
                }.contentShape(Rectangle())
            }.buttonStyle(.plain).disabled(deleted || player.busy)
            Menu {
                if deleted {
                    Button("恢复到视频库") { change(item,["action":"restore"]) }
                    Button("永久删除…") { purge(item) }
                } else if active {
                    Button("停止播放后可管理此视频") { player.stopPlayback() }
                } else {
                    if missing { Button("重新定位…") { repair(item) } }
                    else {
                        Button("重命名与分类…") { editing = item }
                        Button("在访达中显示") {
                            NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath:item.row.string("path"))])
                        }
                    }
                    Button("移到回收站") { change(item,["action":"trash"]) }
                }
            } label: { Image(systemName:"ellipsis") }.menuStyle(.borderlessButton).frame(width:32)
        }.padding(9).background(active ? mint.opacity(0.12) : panel,in:RoundedRectangle(cornerRadius:12))
    }

    private func secondary(_ item:Media) -> String {
        if item.row.flag("missing") || item.row.number("position") > 0 { return item.summary }
        let ext = (item.row.string("filename") as NSString).pathExtension.uppercased()
        let size = ByteCountFormatter.string(fromByteCount:Int64(item.row.number("mediaBytes")),countStyle:.file)
        return [ext,size].filter { !$0.isEmpty }.joined(separator:"  ·  ")
    }

    private func change(_ item:Media,_ fields:Object) {
        player.send(item.change(fields)) { _ in player.refresh(force:true) }
    }

    private func confirmCleanup(_ days:Int) {
        let alert = NSAlert()
        alert.messageText = "自动清理回收站中超过 \(days) 天的视频？"
        alert.informativeText = "立即检查并永久删除超期视频及其字幕，以后在启动或刷新视频库时定期清理。此操作无法撤销。"
        alert.addButton(withTitle:"取消")
        alert.addButton(withTitle:"启用并清理")
        if alert.runModal() == .alertSecondButtonReturn { player.setCleanup(days) }
    }

    private func purge(_ item:Media) {
        let alert = NSAlert()
        alert.messageText = "永久删除「\(item.title)」？"
        alert.informativeText = "视频、播放记录和字幕都会被删除。此操作无法撤销。"
        alert.addButton(withTitle:"取消")
        alert.addButton(withTitle:"永久删除")
        if alert.runModal() == .alertSecondButtonReturn { change(item,["action":"purge"]) }
    }

    private func repair(_ item:Media) {
        let picker = NSOpenPanel()
        picker.message = "选择原视频。校验匹配后会复制到库中，所选文件仍保留。"
        if picker.runModal() == .OK, let url = picker.url {
            change(item,["action":"repair","path":url.path])
        }
    }

    private func directory(_ message:String) -> URL? {
        let picker = NSOpenPanel()
        picker.canChooseFiles = false
        picker.canChooseDirectories = true
        picker.message = message
        return picker.runModal() == .OK ? picker.url : nil
    }

    private func selectRoot(_ reset:Bool) {
        var request: Object = ["op":"selectRoot"]
        if !reset {
            guard let url = directory("后续视频将保存到此处的 Player Videos 子目录。已有视频保留原位并继续显示。") else { return }
            request["path"] = url.path
        }
        player.send(request) { _ in player.refresh(force:true) }
    }

    private func scan() {
        guard let url = directory("递归查找视频，确认数量后才会移入视频库。") else { return }
        scanning = true
        let excluded = player.libraryRoots + [player.data.path]
        DispatchQueue.global(qos:.utility).async {
            let files = VideoFiles.scan(url,excluding:excluded)
            DispatchQueue.main.async {
                scanning = false
                guard player.section == .video else { return }
                guard !files.isEmpty else { player.message = "未找到可移入的视频。请检查文件夹和读取权限。"; return }
                guard files.count <= 1000 else { player.message = "视频超过 1000 部，请分批选择子目录。"; return }
                let alert = NSAlert()
                alert.messageText = "移入 \(files.count) 部视频？"
                alert.informativeText = url.path + "\n包含子目录。每部视频通过解码验证后将移走原文件。重复或失败的文件会留在原处。"
                alert.addButton(withTitle:"移入视频库")
                alert.addButton(withTitle:"取消")
                if alert.runModal() == .alertFirstButtonReturn { player.importVideos(files) }
            }
        }
    }
}

@MainActor
private struct VideoDetails: View {
    @ObservedObject var player: Player
    let item: Media
    @Environment(\.dismiss) private var dismiss
    @State private var name: String
    @State private var favorite: Bool
    @State private var folder: String
    @State private var tags: String
    @State private var kind: String
    @State private var error = ""
    @State private var saving = false

    init(player:Player,item:Media) {
        self.player = player
        self.item = item
        _name = State(initialValue:(item.row.string("filename") as NSString).deletingPathExtension)
        _favorite = State(initialValue:item.organization.flag("favorite"))
        _folder = State(initialValue:item.folder)
        _tags = State(initialValue:item.tags.joined(separator:"，"))
        _kind = State(initialValue:item.organization.string("kind"))
    }

    var body: some View {
        VStack(alignment:.leading,spacing:16) {
            Text("重命名与分类").font(.title2.bold())
            TextField("文件名（不含扩展名）",text:$name)
            Text("同时修改磁盘上的文件名，保留扩展名、播放进度和字幕。").font(.caption).foregroundColor(.secondary)
            Picker("类型",selection:$kind) {
                Text("未分类").tag("")
                Text("电影").tag("movie")
                Text("剧集").tag("series")
            }.pickerStyle(.segmented)
            TextField("分组名称",text:$folder)
            TextField("标签，用逗号分隔",text:$tags)
            Toggle("加入收藏",isOn:$favorite)
            if !error.isEmpty { Text(error).foregroundColor(.orange) }
            HStack {
                Spacer()
                Button("取消") { dismiss() }.keyboardShortcut(.cancelAction)
                Button("保存") { save() }.keyboardShortcut(.defaultAction)
            }
        }.padding(24).frame(width:420).disabled(saving).interactiveDismissDisabled(saving)
    }

    private func save() {
        let labels = tags.components(separatedBy:CharacterSet(charactersIn:",，"))
            .map { $0.trimmingCharacters(in:.whitespacesAndNewlines) }.filter { !$0.isEmpty }
        let org: Object = ["favorite":favorite,"folder":folder.trimmingCharacters(in:.whitespacesAndNewlines),
                           "kind":kind,"tags":labels]
        saving = true
        Bridge.send(item.change(["action":"edit","stem":name,"organization":org])) { reply in
            saving = false
            if let detail = reply["error"] as? String { error = detail }
            else { player.refresh(force:true); dismiss() }
        }
    }
}
