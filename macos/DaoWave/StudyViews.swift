import SwiftUI

@MainActor
struct LibraryTranscriptResults: View {
    @ObservedObject var player: Player
    let videos: [Media]
    @State private var results = [Object]()
    @State private var status = ""
    @State private var version = LatestRequest()
    private static let work = DispatchQueue(label:"com.dao.caption-search",qos:.utility)

    var body: some View {
        VStack(alignment:.leading,spacing:8) {
            Text(status).font(.caption).foregroundColor(.secondary)
            ScrollView {
                LazyVStack(alignment:.leading,spacing:7) {
                    ForEach(results.indices,id:\.self) { i in
                        let hit = results[i]
                        Button {
                            guard let item = videos.first(where: { $0.id == hit.string("id") }) else { return }
                            player.play(item,queue:videos.filter { !$0.row.flag("missing") },startAt:hit.number("start"))
                        } label: {
                            VStack(alignment:.leading,spacing:5) {
                                HStack {
                                    Text(hit.string("title")).lineLimit(1)
                                    Spacer()
                                    Text(clockText(hit.number("start"))).monospacedDigit()
                                }.font(.caption).foregroundColor(mint)
                                Text(hit.string("text")).lineLimit(3)
                                if !hit.string("zh").isEmpty { Text(hit.string("zh")).foregroundColor(.secondary).lineLimit(3) }
                            }.frame(maxWidth:.infinity,alignment:.leading).padding(10)
                                .background(panel,in:RoundedRectangle(cornerRadius:10)).contentShape(Rectangle())
                        }.buttonStyle(.plain)
                    }
                }
            }
        }.onAppear { search() }
            .onChange(of:player.search) { _ in search() }
            .onChange(of:player.videoVersion) { _ in search() }
            .onDisappear { version.invalidate(); results = [] }
    }

    private func search() {
        let query = player.search.trimmingCharacters(in:.whitespacesAndNewlines)
        let gate = version, ticket = gate.issue()
        results = []
        guard !query.isEmpty else { status = "在上方输入原文或中文译文，搜索普通库字幕"; return }
        status = "正在搜索当前音轨的字幕…"
        let media = videos
        Self.work.async {
            let items = media.filter { !$0.row.flag("missing") }
            var rows = [Object]()
            var error = ""
            for start in stride(from:0,to:items.count,by:12) {
                guard gate.current(ticket) else { return }
                let batch = items[start..<min(start+12,items.count)]
                let reply = Bridge.call(["op":"searchCaptions","query":query,"ids":batch.map(\.id)])
                guard let value = reply["value"] as? Object else { error = reply.string("error"); break }
                for var hit in value.rows("hits") {
                    hit["title"] = batch.first { $0.id == hit.string("id") }?.title
                    rows.append(hit)
                    if rows.count == 200 { break }
                }
                if rows.count == 200 { break }
            }
            let final = rows, message = error
            DispatchQueue.main.async {
                guard gate.current(ticket), player.section == .video, !player.unlocked else { return }
                results = message.isEmpty ? final : []
                status = !message.isEmpty ? message : (final.count == 200 ? "显示前 200 句，请细化关键词" : "找到 \(final.count) 句 · 点击跳转")
            }
        }
    }
}

struct StudyRequest: Identifiable {
    let id = UUID()
    let mode:String
    var index = 0
    var title:String { mode == "correct" ? "AI 字幕校对" : mode == "sentence" ? "句子解析" : "视频大纲" }
}

// A review only changes the editor's draft when confirmed. Navigation IDs
// are checked against the exact transcript that was sent to the engine.
@MainActor
struct StudySheet: View {
    @ObservedObject var player: Player
    let request: StudyRequest
    let rows: [Cue]
    var accept: (([Int:String]) -> Void)? = nil
    @Environment(\.dismiss) private var dismiss
    @State private var task: StudyTask?
    @State private var result: Object?
    @State private var progress = "正在准备本地 Gemma…"
    @State private var selected = Set<Int>()

    var body: some View {
        VStack(alignment:.leading,spacing:16) {
            HStack {
                Text(request.title).font(.title2.bold())
                Text("本机处理").font(.caption).foregroundColor(mint)
                Spacer()
                Button(result == nil ? "取消" : "关闭") { dismiss() }.keyboardShortcut(.cancelAction)
            }
            if let output = result {
                if !output.string("error").isEmpty {
                    Text(output.string("error")).foregroundColor(.orange)
                } else {
                    ScrollView {
                        VStack(alignment:.leading,spacing:14) {
                            if request.mode == "sentence", rows.indices.contains(request.index) {
                                Text(rows[request.index].original).font(.title3).foregroundColor(mint)
                                detail("语境与含义",output.string("meaning"))
                                detail("重点表达",output.string("expressions"))
                                detail("语法",output.string("grammar"))
                            } else if request.mode == "outline" {
                                detail("摘要",output.string("summary"))
                                Text((output["keywords"] as? [String] ?? []).joined(separator:"    ")).foregroundColor(mint)
                                if output.flag("sampled") { Text("长视频按时间顺序抽取代表句生成").font(.caption) }
                                ForEach(output.rows("chapters").indices,id:\.self) { n in
                                    let chapter = output.rows("chapters")[n]
                                    let i = Int(chapter.number("id"))
                                    if rows.indices.contains(i) {
                                        Button {
                                            player.jumpToSentence(rows[i])
                                            dismiss()
                                        } label: {
                                            HStack {
                                                Text(clockText(rows[i].start)).monospacedDigit().foregroundColor(mint)
                                                Text(chapter.string("title"))
                                                Spacer()
                                                Image(systemName:"play.fill")
                                            }.padding(10).background(panel,in:RoundedRectangle(cornerRadius:8))
                                        }.buttonStyle(.plain)
                                    }
                                }
                            } else {
                                changes(output.rows("changes"))
                            }
                        }.frame(maxWidth:.infinity,alignment:.leading).textSelection(.enabled)
                    }
                    if request.mode == "correct" && !selected.isEmpty {
                        Button("将 \(selected.count) 处修改应用到草稿") {
                            var edits = [Int:String]()
                            for row in output.rows("changes") {
                                let i = Int(row.number("id"))
                                if selected.contains(i) { edits[i] = row.string("text") }
                            }
                            accept?(edits)
                            dismiss()
                        }.buttonStyle(.borderedProminent)
                    }
                }
                Text("AI 结果可能有误，请对照原片核实。").font(.caption).foregroundColor(.secondary)
            } else {
                Spacer()
                HStack { ProgressView().controlSize(.small); Text(progress) }
                    .frame(maxWidth:.infinity)
            }
            Spacer(minLength:0)
        }.padding(24).frame(width:530,height:440).background(ink).accentColor(mint)
            .onAppear { run() }
            .onChange(of:player.playing?.id) { _ in dismiss() }
            .onChange(of:player.currentTrack) { _ in dismiss() }
            .onDisappear { task?.cancel(); task = nil }
    }
    private func detail(_ name:String,_ value:String) -> some View {
        VStack(alignment:.leading,spacing:5) {
            Text(name).font(.headline)
            Text(value).fixedSize(horizontal:false,vertical:true)
        }
    }
    private func changes(_ list:[Object]) -> some View {
        LazyVStack(alignment:.leading,spacing:10) {
            if list.isEmpty { Text("未发现可自动修正的明显错误。") }
            ForEach(list.indices,id:\.self) { n in
                let i = Int(list[n].number("id"))
                if rows.indices.contains(i) {
                    Toggle(isOn:Binding(get:{ selected.contains(i) },set:{ enabled in
                        if enabled { selected.insert(i) } else { selected.remove(i) }
                    })) {
                        VStack(alignment:.leading) {
                            Text(clockText(rows[i].start) + "   " + rows[i].original).foregroundColor(.secondary)
                            Text(list[n].string("text")).foregroundColor(mint)
                        }
                    }.toggleStyle(.checkbox)
                }
            }
        }
    }
    private func run() {
        let job = StudyTask()
        task = job
        player.studyAccess("study") { config in
            guard task === job else { return }
            if config["error"] != nil { result = config; return }
            job.start(config,mode:request.mode,rows:rows,index:request.index,cpu:player.recognition.cpu,
                      progress:{ progress = $0 }) { value in
                selected = Set(value.rows("changes").map { Int($0.number("id")) })
                result = value
            }
        }
    }
}
