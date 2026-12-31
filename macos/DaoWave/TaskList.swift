import SwiftUI
import AppKit

@MainActor
struct TaskList: View {
    @ObservedObject var player: Player
    private var jobs: [Object] { player.task.rows("jobs") }
    private var history: [Object] { player.task.rows("finished") }
    private let labels = ["running":"处理中","queued":"排队中","paused":"已暂停",
                          "pausing":"正在暂停","cancelling":"正在取消","committing":"正在入库",
                          "failed":"失败","completed":"已完成","cancelled":"已取消"]

    var body: some View {
        LazyVStack(alignment:.leading,spacing:10) {
            HStack {
                Label("后台任务 · \(jobs.count)",systemImage:"list.bullet.rectangle").font(.headline)
                Spacer()
                if !history.isEmpty { Button("清除记录") { player.queueAction("clear") } }
            }
            if jobs.isEmpty && history.isEmpty {
                Text("目前没有后台任务").foregroundColor(.secondary)
            }
            ForEach(jobs + history,id:\.jobID) { job in row(job) }
        }
    }

    private func row(_ job:Object) -> some View {
        let state = job.string("state")
        return VStack(alignment:.leading,spacing:7) {
            Text(job.string("title")).fontWeight(.medium).lineLimit(2)
            HStack {
                Text(labels[state] ?? state).foregroundColor(state == "failed" ? Color.orange : mint)
                Spacer()
                if ["running","queued","paused"].contains(state) {
                    Button(state == "paused" ? "继续" : "暂停") {
                        if state == "paused" && !job.string("importPath").isEmpty {
                            let alert = NSAlert()
                            alert.messageText = "继续移入此视频？"
                            alert.informativeText = job.string("importPath") + "\n验证通过后将移走原文件。"
                            alert.addButton(withTitle:"继续移入")
                            alert.addButton(withTitle:"取消")
                            guard alert.runModal() == .alertFirstButtonReturn else { return }
                        }
                        player.queueAction(state == "paused" ? "resume" : "pause",id:job.jobID)
                    }
                    Button("取消") { player.queueAction("cancel",id:job.jobID) }
                }
            }
            if state == "running" {
                ProgressView(value:min(100,max(0,job.number("percent"))),total:100)
            }
            if !job.string("detail").isEmpty {
                Text(job.string("detail")).font(.caption).foregroundColor(.secondary)
                    .lineLimit(4).fixedSize(horizontal:false,vertical:true).help(job.string("detail"))
            }
        }.padding(11).background(panel,in:RoundedRectangle(cornerRadius:11))
    }
}

private extension Dictionary where Key == String, Value == Any {
    var jobID: String { string("id") }
}
