import SwiftUI
import AppKit

@MainActor
struct CueEditor: View {
    @ObservedObject var player:Player
    @State private var rows: [CueDraft]
    @State private var selected = 0
    @State private var message = ""
    @State private var saving = false
    @State private var imported = false
    @State private var review: StudyRequest?
    @State private var snapshot = [Cue]()
    @State private var undo: [CueDraft]?

    init(player:Player) {
        self.player = player
        _rows = State(initialValue:player.cues.map(CueDraft.init))
        let i = player.cues.lastIndex { $0.start <= player.timeline.position } ?? 0
        _selected = State(initialValue:i)
    }

    var body: some View {
        VStack(alignment:.leading,spacing:16) {
            HStack {
                Text(player.playing?.kind == "music" ? "歌词校对" : "字幕校对").font(.title2.bold())
                Text("共 \(rows.count) 句").foregroundColor(.secondary)
                Spacer()
                if player.playing?.kind == "video" {
                    if let previous = undo {
                        Button("撤销") { rows = previous; undo = nil; selected = 0; message = "" }
                    }
                    Button("校时") { align() }.disabled(rows.count < 3).help("按已识别的语音自动校时")
                    Button("AI 校对") {
                        do {
                            snapshot = try CueDraft.validated(rows)
                            review = StudyRequest(mode:"correct")
                        } catch { message = error.localizedDescription }
                    }.disabled(rows.isEmpty)
                }
                Button("导入…") { load() }
                Button("导出 SRT…") { export() }.disabled(rows.isEmpty)
            }
            HStack(spacing:18) {
                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(spacing:5) {
                            ForEach(rows.indices,id:\.self) { i in
                                Button { selected = i } label: {
                                    HStack {
                                        Text("\(i+1)").font(.caption.monospacedDigit()).foregroundColor(.secondary)
                                        Text(rows[i].original.isEmpty ? "新句子" : rows[i].original).lineLimit(1)
                                        Spacer()
                                    }.padding(10).background(selected == i ? mint.opacity(0.16) : panel,
                                                            in:RoundedRectangle(cornerRadius:8))
                                }.buttonStyle(.plain).id(i)
                            }
                        }
                    }.frame(width:254)
                        .onAppear { proxy.scrollTo(selected,anchor:.center) }
                        .onChange(of:selected) { value in proxy.scrollTo(value) }
                }
                Divider()
                if rows.indices.contains(selected) {
                    fields(binding(selected)).id(selected)
                } else {
                    Text("导入 LRC、SRT、VTT 或 JSON，也可以从当前播放位置添加一句。")
                        .foregroundColor(.secondary).frame(maxWidth:.infinity)
                }
            }
            if !message.isEmpty { Text(message).foregroundColor(.orange).lineLimit(3) }
            HStack {
                Button("添加一句") { insert() }
                Button("删除本句") {
                    rows.remove(at:selected)
                    selected = max(0,min(selected,rows.count-1))
                }.disabled(rows.isEmpty)
                if player.edited {
                    Button("还原原稿…") {
                        let alert = NSAlert()
                        alert.messageText = "移除已保存的校对稿？"
                        alert.informativeText = "恢复当前 AI 结果或外部歌词，未保存的修改也会丢弃。"
                        alert.addButton(withTitle:"还原")
                        alert.addButton(withTitle:"取消")
                        if alert.runModal() == .alertFirstButtonReturn { commit(nil) }
                    }
                }
                Spacer()
                Button("取消") { player.editorPresented = false }.keyboardShortcut(.cancelAction)
                Button("保存校对稿") {
                    do { commit(try CueDraft.validated(rows)) } catch { message = error.localizedDescription }
                }.buttonStyle(.borderedProminent).disabled(rows.isEmpty)
            }
        }.padding(24).frame(width:800,height:514).disabled(saving).interactiveDismissDisabled()
            .sheet(item:$review) { request in
                StudySheet(player:player,request:request,rows:snapshot,accept:{ changes in
                    undo = rows
                    for (i,text) in changes where rows.indices.contains(i) {
                        rows[i].original = text
                    }
                    selected = changes.keys.min() ?? 0
                    message = "已修改草稿，请核对译文，保存后生效。"
                })
            }
    }

    private func align() {
        let input = rows, duration = player.duration
        saving = true
        player.studyAccess("speech") { doc in
            guard doc["error"] == nil else { message = doc.string("error"); saving = false; return }
            DispatchQueue.global(qos:.userInitiated).async {
                let plan = Result { try SpeechAlignment.align(CueDraft.validated(input),speech:Cue.read(doc),duration:duration) }
                DispatchQueue.main.async {
                    saving = false
                    switch plan {
                    case .failure(let error): message = error.localizedDescription
                    case .success(let aligned):
                        undo = input
                        rows = aligned.rows.map(CueDraft.init)
                        message = String(format:"匹配 %d 句 · 偏移 %+.2f 秒 · 时间比例 %.4f · 保存后生效",aligned.matches,aligned.offset,aligned.rate)
                    }
                }
            }
        }
    }

    private func binding(_ index:Int) -> Binding<CueDraft> {
        let fallback = rows[index]
        return Binding(get:{ rows.indices.contains(index) ? rows[index] : fallback },
                       set:{ if rows.indices.contains(index) { rows[index] = $0 } })
    }

    private func fields(_ draft:Binding<CueDraft>) -> some View {
        VStack(alignment:.leading,spacing:8) {
            HStack {
                Text("开始（秒）")
                TextField("起点",text:draft.from).frame(width:82)
                Text("结束（秒）")
                TextField("终点",text:draft.to).frame(width:82)
                Spacer()
                Button("定位") {
                    if let time = Double(draft.wrappedValue.from), time.isFinite, time >= 0 {
                        player.control("seek",min(time,player.duration))
                    }
                }
            }
            Text("原文").font(.headline)
            TextEditor(text:draft.original).font(.body).frame(minHeight:70)
            Text("中文译文（可选）").font(.headline)
            TextEditor(text:draft.translation).font(.body).frame(minHeight:70)
            Text("校对稿单独保存。还原原稿后可重新识别或选择内封字幕。")
                .font(.caption).foregroundColor(.secondary)
        }
    }

    private func insert() {
        let i = rows.isEmpty ? 0 : selected+1
        let start = rows.isEmpty ? player.timeline.position : Double(rows[selected].to) ?? 0
        let limit = i < rows.count ? Double(rows[i].from) ?? start : start+3
        rows.insert(CueDraft(Cue(start:start,end:min(start+3,limit),line:"")),at:i)
        selected = i
    }

    private func commit(_ value:[Cue]?) {
        saving = true
        player.saveCues(value) { error in
            saving = false
            if let error = error { message = error }
            else {
                player.editorPresented = false
                if imported && value != nil && player.partialTranslation && player.task.flag("gemma") && !player.recognition.original {
                    player.retryTranslation()
                }
            }
        }
    }

    private func load() {
        let picker = NSOpenPanel()
        picker.allowedFileTypes = ["srt","vtt","lrc","json"]
        picker.message = "替换编辑器内的草稿，保存后生效。"
        guard picker.runModal() == .OK, let url = picker.url else { return }
        do {
            let attrs = try url.resourceValues(forKeys:[.fileSizeKey,.isRegularFileKey])
            guard attrs.isRegularFile == true, let length = attrs.fileSize, length <= 16 << 20 else {
                message = "请选择不超过 16 MB 的文本文件"; return
            }
            let cues = Cue.sidecar(try String(contentsOf:url,encoding:.utf8))
            guard (1...30000).contains(cues.count) else { message = "未找到可用时间轴，或超过 30000 句"; return }
            rows = cues.map(CueDraft.init)
            undo = nil
            imported = true
            selected = 0
            message = ""
        } catch { message = error.localizedDescription }
    }

    private func export() {
        do {
            let text = Cue.srt(try CueDraft.validated(rows))
            let picker = NSSavePanel()
            picker.allowedFileTypes = ["srt"]
            picker.nameFieldStringValue = "DaoWave.srt"
            if picker.runModal() == .OK, let url = picker.url {
                try text.write(to:url,atomically:true,encoding:.utf8)
            }
        } catch { message = error.localizedDescription }
    }
}
