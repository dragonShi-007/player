import AppKit
import SwiftUI
import UniformTypeIdentifiers

@MainActor
struct DataCenter: View {
    @ObservedObject var player: Player
    @Binding var moving: Bool
    @State private var report = Object()
    @State private var notice = ""
    @State private var progress = ""
    @State private var replace = false

    private var canManage: Bool {
        !moving && !player.busy && !player.unlocked && !player.task.flag("pending") && player.playing == nil
    }

    var body: some View {
        VStack(alignment:.leading,spacing:14) {
            if moving {
                ProgressView(progress).controlSize(.small)
            } else if player.playing != nil {
                HStack {
                    Text("请先停止播放，再检查或修改本机数据。")
                    Spacer()
                    Button("停止播放") { player.stopPlayback() }
                }
            } else if player.task.flag("pending") {
                Text("队列中还有任务，请先完成或取消任务。暂停的任务会保留。")
            }
            if !notice.isEmpty {
                Text(notice).fixedSize(horizontal:false,vertical:true).textSelection(.enabled)
                    .padding(10).frame(maxWidth:.infinity,alignment:.leading)
                    .background(panel,in:RoundedRectangle(cornerRadius:9))
            }
            HStack {
                Label("空间与失效文件",systemImage:"internaldrive").font(.headline)
                Spacer()
                Button(report.isEmpty ? "检查本机数据" : "重新检查") { inspect() }.disabled(!canManage)
            }
            if report.isEmpty {
                hint("检查模型、歌词和索引占用，列出离线目录及找不到的媒体。外接硬盘上的文件不会被移除。")
            } else { usage }
            Divider()
            Label("备份与恢复",systemImage:"externaldrive.badge.timemachine").font(.headline)
            hint("ZIP 包含普通视频的字幕与进度、歌词、校对稿、歌单、收藏、歌曲资料与自选封面、单曲设置、听歌记录和播放及识别偏好。备份未加密，包含歌曲路径，请妥善保管。")
            hint("不包含音视频原件、模型、隐私库或凭据。先接入外接盘。恢复时需有对应的媒体库，歌单按原路径关联。")
            Toggle("覆盖已有同名记录",isOn:$replace).disabled(moving)
            hint(replace ? "同名记录将整份替换，包括歌单和统计。建议先备份当前数据。" : "默认只补齐缺失记录。已有歌单、统计及其他同名文件都将保留。")
            HStack {
                Button("导出 ZIP…") { exportBackup() }
                Button("选择备份并预览…") { preview() }
            }.disabled(!canManage)
        }
    }

    private func hint(_ text:String) -> some View {
        Text(text).font(.caption).foregroundColor(.secondary).fixedSize(horizontal:false,vertical:true)
    }

    private func size(_ bytes:Double) -> String {
        ByteCountFormatter.string(fromByteCount:Int64(bytes),countStyle:.file)
    }

    private var usage: some View {
        VStack(alignment:.leading,spacing:10) {
            HStack(spacing:12) {
                tile("本地模型","models")
                tile("歌词与校对","lyrics")
                tile("歌单与记录","records")
                tile("可重建缓存","cache")
            }
            HStack {
                Text("失效或离线 · \(Int(report.number("missingCount"))) 项")
                Spacer()
                Button("清理可重建缓存…") { clean() }
                    .disabled(!canManage || report.number("cacheCount") == 0)
            }
            hint("仅清理音乐标签和响度缓存。视频库及回收站容量可在「存储空间」查看。")
            if let names = report["missing"] as? [String], !names.isEmpty {
                DisclosureGroup("查看失效项（最多 100 项）") {
                    VStack(alignment:.leading,spacing:6) {
                        ForEach(names.indices,id:\.self) { i in
                            Text(verbatim:names[i]).font(.caption).textSelection(.enabled)
                        }
                    }.frame(maxWidth:.infinity,alignment:.leading)
                }
            }
        }
    }

    private func tile(_ name:String,_ key:String) -> some View {
        VStack(alignment:.leading,spacing:6) {
            Text(name).font(.caption).foregroundColor(.secondary)
            Text(size(report.number(key))).font(.headline.monospacedDigit()).lineLimit(1).minimumScaleFactor(0.65)
        }.padding(10).frame(maxWidth:.infinity,alignment:.leading)
            .background(panel,in:RoundedRectangle(cornerRadius:10))
    }

    private func start(_ label:String,_ request:Object,_ completion:@escaping (Object) -> Void) {
        guard canManage else { return }
        moving = true
        progress = label
        notice = ""
        player.prepareMaintenance(cleaning:request.string("op") == "cleanData") {
            Bridge.send(request) { response in
                if let error = response["error"] as? String { finish(error); return }
                completion(response["value"] as? Object ?? [:])
            }
        }
    }

    private func finish(_ text:String) {
        player.busy = false
        moving = false
        notice = text
    }

    private func inspect() {
        start("正在检查本机数据…",["op":"inspectData"]) { snapshot in
            report = snapshot
            finish("")
        }
    }

    private func clean() {
        let alert = NSAlert()
        alert.messageText = "清理约 \(size(report.number("cache"))) 的可重建缓存？"
        alert.informativeText = "下次浏览音乐或开启响度均衡时将重新分析。字幕、歌词、校对稿、播放记录、模型和媒体原件都会保留。"
        alert.addButton(withTitle:"取消")
        alert.addButton(withTitle:"清理缓存")
        guard alert.runModal() == .alertSecondButtonReturn else { return }
        start("正在清理缓存…",["op":"cleanData"]) { result in
            PosterCache.shared.clear()
            LibraryArt.clearCache()
            player.groups.clear()
            report = [:]
            finish("已清理 \(Int(result.number("count"))) 个缓存文件，释放 \(size(result.number("bytes")))。")
        }
    }

    private func exportBackup() {
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.zip]
        panel.nameFieldStringValue = "DaoWave-\(ListeningHistory.day(Date())).zip"
        guard panel.runModal() == .OK, let url = panel.url else { return }
        do {
            let settings = BackupSettings(playback:player.options,recognition:player.recognition)
            let prefs = try settings.document()
            start("正在备份普通库数据…",["op":"exportData","path":url.path,"preferences":prefs]) { result in
                finish("已保存 \(url.lastPathComponent) · \(Int(result.number("count"))) 条记录 · \(size(result.number("bytes")))")
            }
        } catch { notice = error.localizedDescription }
    }

    private func preview() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.zip]
        panel.allowsMultipleSelection = false
        guard panel.runModal() == .OK, let url = panel.url else { return }
        start("正在校验备份与本机媒体…",["op":"prepareRestore","path":url.path,"replace":replace]) { plan in
            let token = plan.string("token")
            do {
                let options = try BackupSettings.decode(plan["preferences"] as? Object ?? [:],keeping:player.options)
                let alert = NSAlert()
                alert.messageText = "从 \(url.lastPathComponent) 恢复？"
                let mode = plan.flag("replace") ? "其中 \(Int(plan.number("overwrites"))) 项将整份覆盖。" : "保留同名记录。"
                alert.informativeText = "将写入 \(Int(plan.number("count"))) 项，跳过 \(Int(plan.number("skipped"))) 项。\(mode)不会修改音视频原件。"
                let include = NSButton(checkboxWithTitle:"同时恢复播放与本地识别偏好",target:nil,action:nil)
                include.state = .off
                if options != nil { alert.accessoryView = include }
                alert.addButton(withTitle:"取消")
                alert.addButton(withTitle:"确认恢复")
                let confirm = alert.runModal() == .alertSecondButtonReturn
                publish(token,confirm:confirm,options:include.state == .on ? options : nil)
            } catch {
                publish(token,confirm:false,options:nil,cancellation:"偏好设置无效，已取消恢复。")
            }
        }
    }

    private func publish(_ token:String,confirm:Bool,options:BackupSettings?,cancellation:String = "已取消恢复。") {
        progress = confirm ? "正在写入并重新加载数据…" : "正在取消…"
        Bridge.send(["op":"finishRestore","token":token,"confirm":confirm]) { response in
            if let error = response["error"] as? String { finish(error); return }
            guard confirm else { finish(cancellation); return }
            if let options = options {
                player.options = options.playback
                player.recognition = options.recognition
            }
            let result = response["value"] as? Object ?? [:]
            report = [:]
            player.reloadRecords {
                finish("已恢复 \(Int(result.number("count"))) 项，跳过 \(Int(result.number("skipped"))) 项。")
            }
        }
    }
}
