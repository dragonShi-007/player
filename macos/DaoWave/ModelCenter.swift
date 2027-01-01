import SwiftUI
import AppKit

@MainActor
struct ModelCenter: View {
    @ObservedObject var player: Player
    private var profile: Object { player.task["profile"] as? Object ?? [:] }
    private var usage: Object { player.task["usage"] as? Object ?? [:] }
    private var pending: Bool { player.task.flag("pending") }
    private var engine: Bool { player.task.flag("engine") }

    var body: some View {
        VStack(alignment:.leading,spacing:14) {
            HStack {
                Text("模型管理中心").font(.headline)
                Spacer()
                Button { player.taskState() } label: { Image(systemName:"arrow.clockwise") }
                    .buttonStyle(DaoButtonStyle(.tool)).help("刷新模型和内存信息")
            }
            Picker("本地 AI",selection:$player.modelTab) {
                Text("模型").tag(0)
                Text("识别设置").tag(1)
                Text("任务 \(player.task.rows("jobs").count)").tag(2)
            }.pickerStyle(.segmented).labelsHidden()
            ScrollView {
                VStack(alignment:.leading,spacing:14) {
                    if !engine {
                        Button("安装配套引擎…") { player.installEngine() }
                        Text("精简版请先选择同次构建的 learning-engine。")
                            .font(.caption).foregroundColor(.secondary)
                    }
                    if player.modelTab == 0 {
                        inventory
                    } else if player.modelTab == 1 {
                        recognition
                        hardware
                    } else {
                        TaskList(player:player)
                        if !pending && player.task.rows("finished").isEmpty {
                            Text("暂无后台任务").foregroundColor(.secondary)
                        }
                    }
                }.frame(maxWidth:.infinity,alignment:.leading).padding(.trailing,6)
            }
        }.buttonStyle(DaoButtonStyle(.secondary)).padding(14).frame(minWidth:285,idealWidth:348,maxWidth:414,maxHeight:.infinity)
            .background(panel,in:RoundedRectangle(cornerRadius:16))
            .onAppear { player.taskState(); if pending { player.modelTab = 2 } }
    }

    private var inventory: some View {
        VStack(alignment:.leading,spacing:12) {
            ForEach(["whisper","gemma","vocals"],id:\.self) { id in card(id) }
            Picker("下载来源",selection:$player.recognition.mirror) {
                Text("自动优先镜像").tag("auto")
                Text("国内镜像").tag("china")
                Text("官方源").tag("official")
            }
            Label("仅在线安装和修复模型时联网",systemImage:"lock.shield")
                .font(.subheadline).foregroundColor(mint)
            Text("Whisper 和 Gemma 从所选镜像或 Hugging Face 下载，UVR 使用 GitHub。下载服务可见 IP 和模型文件名。不会上传媒体、字幕或歌词。离线导入不会回退到联网下载。")
                .font(.caption).foregroundColor(.secondary).fixedSize(horizontal:false,vertical:true)
        }
    }

    private func title(_ id:String) -> String {
        switch id {
        case "whisper": return "Whisper Large V3 Turbo"
        case "vocals": return "UVR MDX"
        default: return "Gemma 3 · 12B"
        }
    }
    private func fileName(_ id:String) -> String {
        switch id {
        case "whisper": return "model.bin"
        case "vocals": return "UVR-MDX-NET-Voc_FT.onnx"
        default: return "gemma-3-12b-it-Q5_K_M.gguf"
        }
    }
    private func size(_ bytes:Double) -> String {
        ByteCountFormatter.string(fromByteCount:Int64(bytes),countStyle:.file)
    }
    private func card(_ id:String) -> some View {
        let record = player.task.rows("inventory").first { $0.string("id") == id } ?? [:]
        let ready = record.flag("ready")
        return VStack(alignment:.leading,spacing:10) {
            HStack {
                Text(title(id)).fontWeight(.semibold)
                Spacer()
                Image(systemName:ready ? "checkmark.circle.fill" : "arrow.down.circle")
                    .foregroundColor(ready ? mint : Color.secondary)
                    .accessibilityLabel(ready ? "已安装" : "未就绪")
            }
            HStack {
                Text(id == "whisper" ? "语音识别" : id == "gemma" ? "中文翻译" : "人声分离")
                Spacer()
                Text(size(record.number("bytes")) + " / " + size(record.number("expected")))
            }.font(.caption).foregroundColor(.secondary)
            HStack {
                Button(ready ? "在线校验修复" : "在线安装") { player.runTask(id); player.modelTab = 2 }
                    .buttonStyle(DaoButtonStyle(ready ? .secondary : .primary)).disabled(!engine)
                Button("离线导入…") {
                    if let path = directory("选择包含 " + fileName(id) + " 的目录") {
                        player.runTask(id,offline:path)
                        player.modelTab = 2
                    }
                }.disabled(!engine)
                Spacer()
                Button { remove(id) } label: { Image(systemName:"trash") }
                    .buttonStyle(DaoButtonStyle(.tool)).disabled(pending || record.number("bytes") == 0).help("移除模型与下载残留")
            }.controlSize(.small)
        }.padding(12).background(ready ? mint.opacity(0.06) : panel,in:RoundedRectangle(cornerRadius:12))
    }

    private var recognition: some View {
        VStack(alignment:.leading,spacing:11) {
            Label("原声语言",systemImage:"waveform").font(.headline)
            language("视频",$player.recognition.video)
            language("歌词",$player.recognition.music)
            Toggle("仅提取原文",isOn:$player.recognition.original)
            Toggle("识别前过滤非对白",isOn:$player.recognition.filterVideoSounds)
            Text("仅用于视频。保留可能含对白的片段。若有漏句，可关闭后重新生成字幕。")
                .font(.caption).foregroundColor(.secondary).fixedSize(horizontal:false,vertical:true)
            Toggle("识别歌词前分离人声",isOn:$player.recognition.vocals)
                .disabled(!player.task.flag("vocals") && !player.recognition.vocals)
            Toggle("优化歌词分段与重复句",isOn:$player.recognition.enhance)
            Text("设置对新任务生效。分离只用于识别，播放保留原曲。启用 UVR 后可用原曲复核疑似重复句，复核需要兼容的识别后端。")
                .font(.caption).foregroundColor(.secondary).fixedSize(horizontal:false,vertical:true)
        }
    }
    private func language(_ title:String,_ value:Binding<String>) -> some View {
        Picker(title,selection:value) {
            ForEach(RecognitionOptions.languages.indices,id:\.self) { i in
                Text(RecognitionOptions.languages[i].1).tag(RecognitionOptions.languages[i].0)
            }
        }
    }

    private var hardware: some View {
        let tier = profile.string("tier")
        let mode = tier == "compact" ? "节省内存" : tier == "large" ? "高性能" : "均衡"
        return VStack(alignment:.leading,spacing:11) {
            Divider()
            Label("硬件加速",systemImage:"cpu").font(.headline)
            Toggle("仅使用 CPU",isOn:$player.recognition.cpu)
            if profile.flag("appleSilicon") {
                Toggle("自动并行识别与翻译",isOn:$player.recognition.allowParallel)
                    .disabled(player.recognition.cpu || player.recognition.original)
                Text("内存至少 32 GiB 且任务开始时可用至少 16 GiB 时，Whisper 用 CPU 识别，Gemma 用 Metal 同步翻译。关闭后可优先使用 MLX 识别。")
                    .font(.caption).foregroundColor(.secondary).fixedSize(horizontal:false,vertical:true)
                HStack {
                    Button("选择 MLX 目录…") {
                        if let path = directory("选择含 config.json 和 MLX Whisper 权重的本机目录") {
                            player.manageModel(["op":"bindMlx","path":path])
                        }
                    }
                    if !player.task.string("mlx").isEmpty {
                        Button("解绑") { player.manageModel(["op":"bindMlx","unbind":true]) }
                    }
                }.controlSize(.small).disabled(pending)
                if !player.task.string("mlx").isEmpty {
                    Text(player.task.string("mlx")).font(.caption).lineLimit(2).truncationMode(.middle)
                }
                Text("支持 MLX 的引擎会尝试加速识别，保留 Whisper 供 CPU 回退。Gemma 优先使用 Metal，人声分离优先尝试 Core ML。")
                    .font(.caption).foregroundColor(.secondary).fixedSize(horizontal:false,vertical:true)
            }
            Text("可用内存 \(Int(profile.number("availableGiB"))) / \(Int(profile.number("totalGiB"))) GiB")
            Text("\(mode) · 最多 \(Int(profile.number("threads"))) 线程 · 播放时降低负载")
                .font(.caption).foregroundColor(.secondary)
            if !usage.isEmpty {
                Divider()
                Text("上次推理").font(.headline)
                if let mode = ["parallel":"并行识别与翻译","fallback":"已回退到串行翻译","serial":"串行翻译"][usage.string("translationMode")] {
                    Text(mode).foregroundColor(mint)
                }
                ForEach(["speech","translation","vocals"],id:\.self) { key in
                    if !usage.string(key).isEmpty {
                        HStack {
                            Text(key == "speech" ? "识别" : key == "translation" ? "翻译" : "分离")
                            Spacer()
                            Text(usage.string(key)).foregroundColor(mint)
                        }
                    }
                }
                if !usage.string("soundFilterStatus").isEmpty {
                    Text(String(format:"音频分类 · 本次跳过 %.1f 秒",usage.number("skippedSeconds")))
                    if usage.string("soundFilterStatus") == "fallback" {
                        Text("分类不可用，已恢复常规识别").foregroundColor(.secondary)
                    }
                }
                Text("进程峰值 \(size(usage.number("peakBytes"))) · \(Int(usage.number("threads"))) 线程")
                Text(String(format:"总耗时 %.1f 秒",usage.number("elapsedMs") / 1000))
                if usage.number("firstTranslationMs") > 0 {
                    Text(String(format:"首句译文 %.1f 秒",usage.number("firstTranslationMs") / 1000))
                }
                if usage.number("firstSentenceMs") > 0 {
                    Text(String(format:"首句 %.1f 秒",usage.number("firstSentenceMs") / 1000))
                }
            }
        }.font(.callout)
    }

    private func directory(_ message:String) -> String? {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.message = message
        return panel.runModal() == .OK ? panel.url?.path : nil
    }
    private func remove(_ id:String) {
        let alert = NSAlert()
        alert.messageText = "移除 " + title(id) + "？"
        alert.informativeText = "将删除应用目录中的权重及未完成下载，保留媒体、字幕、校对稿和外部模型目录。"
        alert.addButton(withTitle:"移除")
        alert.addButton(withTitle:"取消")
        if alert.runModal() == .alertFirstButtonReturn {
            player.manageModel(["op":"removeModel","model":id])
        }
    }
}
