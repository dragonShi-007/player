import SwiftUI
import AppKit

@MainActor
struct MusicBrowser: View {
    @ObservedObject var player: Player
    @State private var view: MusicView = .all
    @State private var editing: Media?
    @State private var selected: MusicGroup.Key?

    var body: some View {
        let groups = groupsForView()
        let current = groups.first { $0.id == selected }
        VStack(spacing:12) {
            HStack(spacing:0) {
                ForEach(MusicView.allCases,id:\.self) { mode in
                    Button {
                        view = mode
                        selected = nil
                        player.search = ""
                    } label: {
                        Text(mode.rawValue).font(.system(size:13,weight:.medium)).lineLimit(1)
                            .frame(maxWidth:.infinity,minHeight:31).contentShape(Rectangle())
                    }.buttonStyle(DaoButtonStyle(.row,selected:view == mode))
                }
            }.padding(3).background(Color.black.opacity(0.24),in:RoundedRectangle(cornerRadius:12))
            if let current = current {
                HStack {
                    Button { selected = nil; player.search = "" } label: { Image(systemName:"chevron.left") }
                        .buttonStyle(DaoButtonStyle(.tool)).help("返回" + view.rawValue)
                    Text(current.id.name).font(.headline).lineLimit(1)
                    Spacer()
                    if view == .lists {
                        Menu {
                            Button("重命名…") { namePrompt(current.id.name) }
                            Button("删除歌单…") { removeList(current.id.name) }
                        } label: { Image(systemName:"ellipsis") }.fixedSize()
                    }
                }
                if current.unmatched > 0 {
                    Text("有 \(current.unmatched) 首尚未加入音乐库，添加原路径文件后可重新匹配。")
                        .font(.caption).foregroundColor(.secondary).fixedSize(horizontal:false,vertical:true)
                }
            } else if view == .lists {
                HStack {
                    Button { namePrompt(nil) } label: { Label("新建歌单",systemImage:"plus") }
                    Spacer()
                    Button("导入旧版备份…") { importBackup() }
                }.buttonStyle(DaoButtonStyle(.secondary)).controlSize(.small)
            }
            ScrollView {
                if view == .all || current != nil {
                    tracks(current?.tracks ?? player.music, list:view == .lists ? current?.id.name : nil)
                } else {
                    categories(groups)
                }
            }.id(selected)
        }.padding(.horizontal,10).padding(.top,12)
            .frame(minWidth:265,idealWidth:350,maxWidth:410,maxHeight:.infinity,alignment:.top)
            .background(Color.white.opacity(0.027),in:RoundedRectangle(cornerRadius:18))
            .sheet(item:$editing) { SongEditor(player:player,item:$0) }
    }

    private func groupsForView() -> [MusicGroup] {
        if view == .smart {
            let year = ListeningHistory.calendar.component(.year,from:Date())
            return player.groups.smart(year:year) {
                player.picks.groups(player.music,year:player.listening.history.years[year] ?? ListeningYear())
            }
        }
        return player.groups.groups(view,tracks:player.music,lists:player.lists)
    }

    private func categories(_ groups:[MusicGroup]) -> some View {
        let matches = groups.filter { group in
            player.search.isEmpty || group.id.name.localizedCaseInsensitiveContains(player.search) ||
                group.id.detail.localizedCaseInsensitiveContains(player.search) ||
                group.tracks.contains { $0.matches(player.search) }
        }
        return LazyVStack(spacing:7) {
            if matches.isEmpty {
                Text(view == .lists && groups.isEmpty ? "新建歌单，或导入旧版 ZIP 备份" : "没有匹配的分组")
                    .foregroundColor(.secondary).padding(.top,32)
            }
            ForEach(matches) { group in
                Button {
                    player.search = ""
                    selected = group.id
                } label: {
                    HStack(spacing:12) {
                        if let first = group.tracks.first {
                            LibraryArt(item:first,size:48).clipShape(RoundedRectangle(cornerRadius:view == .artists ? 24 : 8))
                        } else {
                            Image(systemName:"music.note.list").frame(width:48,height:48).foregroundColor(mint)
                                .background(mint.opacity(0.09),in:RoundedRectangle(cornerRadius:10))
                        }
                        VStack(alignment:.leading,spacing:5) {
                            Text(group.id.name).fontWeight(.medium).lineLimit(1)
                            Text([group.id.detail,"\(group.tracks.count) 首"].filter { !$0.isEmpty }.joined(separator:" · "))
                                .foregroundColor(.secondary).font(.caption).lineLimit(1)
                        }
                        Spacer()
                        Image(systemName:"chevron.right").font(.caption).foregroundColor(.secondary)
                    }.padding(10).background(panel,in:RoundedRectangle(cornerRadius:12)).contentShape(Rectangle())
                }.buttonStyle(DaoButtonStyle(.row))
            }
        }
    }

    private func tracks(_ tracks:[Media], list:String?) -> some View {
        let page = player.groups.visible(tracks,mode:view,group:selected,search:player.search)
        let rows = page.entries, queue = page.playable
        return LazyVStack(spacing:5) {
            if let first = queue.first {
                HStack {
                    Button { player.play(first,queue:queue) } label: {
                        Label("播放全部",systemImage:"play.fill").font(.caption.bold())
                    }.buttonStyle(DaoButtonStyle(.primary)).controlSize(.small).disabled(player.busy)
                    Spacer()
                    Menu {
                        ForEach(MusicOrder.allCases,id:\.self) { order in
                            Button(order.rawValue) { player.options.musicOrder = order }
                        }
                    } label: { Text(player.options.musicOrder.rawValue).font(.caption) }.frame(width:105)
                }.padding(.horizontal,6).padding(.bottom,6)
            }
            if rows.isEmpty {
                Text(view == .smart ? "收藏或播放歌曲后，这里会自动更新" : (list == nil ? "添加音乐或更换搜索词" : "在歌曲旁的菜单中添加到此歌单"))
                    .foregroundColor(.secondary).padding(.top,32)
            }
            ForEach(rows) { entry in
                let i = entry.index, track = entry.track
                HStack(spacing:8) {
                    Button { player.play(track,queue:queue) } label: {
                        HStack(spacing:10) {
                            ZStack {
                                LibraryArt(item:track,size:42)
                                if player.playing?.id == track.id {
                                    RoundedRectangle(cornerRadius:7).fill(Color.black.opacity(0.55))
                                    Image(systemName:player.paused ? "pause.fill" : "waveform").foregroundColor(mint)
                                }
                            }.frame(width:42,height:42)
                            VStack(alignment:.leading,spacing:4) {
                                Text(track.title).fontWeight(.medium).lineLimit(1)
                                    .foregroundColor(player.playing?.id == track.id ? mint : .white)
                                Text(summary(track)).font(.caption).foregroundColor(.secondary).lineLimit(1)
                            }
                            Spacer(minLength:0)
                            if track.row.number("duration") > 0 {
                                Text(clockText(track.row.number("duration"))).font(.caption.monospacedDigit())
                                    .foregroundColor(.secondary)
                            }
                        }.contentShape(Rectangle())
                    }.buttonStyle(DaoButtonStyle(.row)).disabled(player.busy || track.row.flag("missing"))
                    if player.picks.favorites.contains(track.id) {
                        Image(systemName:"heart.fill").font(.caption).foregroundColor(mint)
                    }
                    Menu {
                        Button(player.picks.favorites.contains(track.id) ? "取消收藏" : "收藏歌曲") { player.favorite(track) }
                        if player.playing?.kind == "music", player.playing?.id != track.id, !track.row.flag("missing") {
                            Button("下一首播放") { player.editQueue(.next(track)) }
                            Button("加入队尾") { player.editQueue(.append(track)) }
                        }
                        Divider()
                        fileMenu(track)
                        Divider()
                        Button("新建歌单…") { namePrompt(nil,adding:track.id) }
                        if !player.lists.isEmpty {
                            Menu("添加到歌单") {
                                ForEach(player.lists) { item in
                                    Button(item.name) { player.changeList("add",name:item.name,value:track.id) }
                                        .disabled(item.paths.contains(track.id))
                                }
                            }
                        }
                        if let name = list {
                            Divider()
                            Button("上移") {
                                if i > 0 { player.changeList("up",name:name,value:track.id,neighbor:rows[i-1].id) }
                            }.disabled(i == 0 || !player.search.isEmpty)
                            Button("下移") {
                                if i+1 < rows.count { player.changeList("down",name:name,value:track.id,neighbor:rows[i+1].id) }
                            }.disabled(i+1 == rows.count || !player.search.isEmpty)
                            Button("从歌单移除") { player.changeList("remove",name:name,value:track.id) }
                        }
                    } label: { Image(systemName:"ellipsis") }.menuStyle(.borderlessButton).frame(width:30).help("管理歌曲、文件和歌单")
                }.padding(8).background(player.playing?.id == track.id ? mint.opacity(0.12) : Color.clear,
                                         in:RoundedRectangle(cornerRadius:11))
            }
        }
    }

    private func summary(_ track:Media) -> String {
        if track.row.flag("missing") { return "文件失效 · 点右侧菜单重新定位" }
        let count = player.picks.profile(track.id).plays ?? 0
        if count > 0 && view == .smart { return "播放 \(count) 次 · " + track.summary }
        return track.row.flag("linked") ? track.summary : "已托管 · " + track.summary
    }

    @ViewBuilder
    private func fileMenu(_ track:Media) -> some View {
        Button("编辑歌曲信息与封面…") { editing = track }.disabled(player.busy)
        Menu("文件管理") {
            if track.row.flag("missing") {
                Button("重新定位文件…") {
                    let open = NSOpenPanel()
                    open.allowedFileTypes = FinderMedia.audioExtensions
                    open.message = "重新关联「" + track.title + "」，保留歌单和本曲设置。"
                    if open.runModal() == .OK, let url = open.url {
                        player.changeSongFile(track,action:"locate",file:url.path)
                    }
                }
            } else {
                Button("在访达中显示") { NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath:track.id)]) }
                if track.row.flag("linked") {
                    Button("复制到音乐库") { player.changeSongFile(track,action:"copy") }
                    Button("移入音乐库…") {
                        confirm(track,"move","移入音乐库","原位置将不再保留此歌曲及独用的同名歌词。")
                    }
                } else {
                    Button("从磁盘删除…") {
                        player.send(["op":"songFile","action":"files","path":track.id]) { result in
                            guard let files = result["files"] as? [String], !files.isEmpty else { return }
                            confirm(track,"delete","永久删除","以下文件无法恢复。\n" + files.joined(separator:"\n"),files)
                        }
                    }
                }
            }
            Divider()
            Button("从音乐库移除…") {
                confirm(track,"forget","从音乐库移除","移除歌单引用、收藏和本曲设置。保留磁盘上的歌曲和歌词。")
            }
        }.disabled(player.busy)
    }

    private func confirm(_ track:Media,_ action:String,_ title:String,_ detail:String,_ files:[String] = []) {
        let alert = NSAlert()
        alert.alertStyle = .warning
        alert.messageText = title + "「" + track.title + "」？"
        alert.informativeText = detail + "\n\n" + track.id
        alert.addButton(withTitle:"取消")
        alert.addButton(withTitle:title)
        if alert.runModal() == .alertSecondButtonReturn { player.changeSongFile(track,action:action,files:files) }
    }

    private func namePrompt(_ old:String?, adding:String? = nil) {
        let prompt = NSAlert()
        prompt.messageText = old == nil ? "新建歌单" : "重命名歌单"
        let input = NSTextField(frame:NSRect(x:0,y:0,width:260,height:24))
        input.stringValue = old ?? ""
        input.placeholderString = "歌单名称"
        prompt.accessoryView = input
        prompt.window.initialFirstResponder = input
        prompt.addButton(withTitle:"保存")
        prompt.addButton(withTitle:"取消")
        guard prompt.runModal() == .alertFirstButtonReturn else { return }
        let name = input.stringValue.trimmingCharacters(in:.whitespacesAndNewlines)
        player.changeList(old == nil ? "create" : "rename",name:old ?? "",value:name) {
            if let path = adding { player.changeList("add",name:name,value:path) }
            if view == .lists { selected = MusicGroup.Key(name:name, detail:"") }
        }
    }

    private func removeList(_ name:String) {
        let prompt = NSAlert()
        prompt.messageText = "删除歌单「\(name)」？"
        prompt.informativeText = "音乐库和磁盘中的原文件都会保留。"
        prompt.addButton(withTitle:"删除歌单")
        prompt.addButton(withTitle:"取消")
        if prompt.runModal() == .alertFirstButtonReturn {
            player.changeList("delete",name:name) { selected = nil }
        }
    }

    private func importBackup() {
        let picker = NSOpenPanel()
        picker.allowedFileTypes = ["zip"]
        picker.message = "仅合并旧版 DaoWave 备份中的歌单。同名歌单自动去重，不导入媒体或其他设置。"
        if picker.runModal() == .OK, let file = picker.url {
            player.changeList("import",value:file.path) {
                player.message = "歌单合并完成，现有 \(player.lists.count) 个歌单。"
            }
        }
    }
}
