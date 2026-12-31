import SwiftUI
import Combine
import AppKit

private struct Ranking {
    let name: String
    let artist: String
    let seconds: Double
}

@MainActor
struct ListeningDashboard: View {
    @ObservedObject var player: Player
    @State private var year = ListeningHistory.calendar.component(.year,from:Date())
    @State private var tab = "年度歌曲"
    @State private var history = ListeningHistory()
    @State private var now = Date()
    private let timer = Timer.publish(every:5,on:.main,in:.common).autoconnect()
    private var currentYear: Int { ListeningHistory.calendar.component(.year,from:now) }
    private var totals: ListeningYear { history.years[year] ?? ListeningYear() }
    private var today: Double { history.years[currentYear]?.days[ListeningHistory.day(now)] ?? 0 }

    private var rows: [Ranking] {
        if tab == "每日明细" {
            return totals.days.map { Ranking(name:$0.key,artist:"",seconds:$0.value) }.sorted { $0.name > $1.name }
        }
        let entries: [Ranking]
        if tab == "年度歌曲" {
            entries = totals.songs.map { Ranking(name:$0.key.title,artist:$0.key.artist,seconds:$0.value) }
        } else {
            entries = totals.artists.map { Ranking(name:$0.key,artist:"",seconds:$0.value) }
        }
        return Array(entries.sorted { a,b in
            if a.seconds != b.seconds { return a.seconds > b.seconds }
            return (a.name,a.artist) < (b.name,b.artist)
        }.prefix(50))
    }

    var body: some View {
        VStack(alignment:.leading,spacing:16) {
            HStack {
                Toggle("记录听歌时长、次数和最近播放",isOn:$player.options.countMusic)
                Spacer()
                Button("清空记录…") { clear() }
                Picker("年份",selection:$year) {
                    ForEach(Set(history.years.keys).union([currentYear]).sorted(by:>),id:\.self) { Text(String($0)) }
                }.labelsHidden().frame(width:88)
            }
            if player.listening.readFailed {
                Text("记录无法读取，已停止写入。请先备份 music/listening-v1.json。").foregroundColor(.orange)
            }
            HStack(spacing:10) {
                summary("今天",duration(today))
                summary("\(String(year)) 年累计",duration(totals.total))
                summary("听歌天数","\(totals.days.count) 天")
            }
            week
            Picker("排行或明细",selection:$tab) {
                ForEach(["年度歌曲","歌手排行","每日明细"],id:\.self) { Text($0) }
            }.pickerStyle(.segmented).labelsHidden()
            ranking
            Text("仅统计本机音乐实际播放时长，歌曲按标题与歌手合并。年度排行最多显示前 50 名。")
                .font(.caption).foregroundColor(.secondary).fixedSize(horizontal:false,vertical:true)
        }.onAppear { refresh() }.onReceive(timer) { _ in refresh() }
    }

    private var week: some View {
        let calendar = ListeningHistory.calendar
        let dates = (-6...0).compactMap { calendar.date(byAdding:.day,value:$0,to:now) }
        let times = dates.map { date in
            history.years[calendar.component(.year,from:date)]?.days[ListeningHistory.day(date)] ?? 0
        }
        let peak = max(1,times.max() ?? 1)
        return VStack(alignment:.leading,spacing:7) {
            Text("最近七天").font(.caption).foregroundColor(.secondary)
            HStack(alignment:.bottom,spacing:10) {
                ForEach(dates.indices,id:\.self) { i in
                    VStack(spacing:6) {
                        Text(times[i] == 0 ? "—" : duration(times[i])).lineLimit(1).minimumScaleFactor(0.65)
                        RoundedRectangle(cornerRadius:4).fill(times[i] == 0 ? panel : mint.opacity(0.85))
                            .frame(height:max(3,CGFloat(times[i]/peak)*52))
                        Text(String(ListeningHistory.day(dates[i]).suffix(5))).foregroundColor(.secondary)
                    }.frame(maxWidth:.infinity).font(.caption.monospacedDigit())
                }
            }
        }.padding(12).background(panel,in:RoundedRectangle(cornerRadius:12))
    }

    private var ranking: some View {
        let entries = rows
        return LazyVStack(spacing:9) {
            if entries.isEmpty {
                Text("这一年还没有听歌记录").foregroundColor(.secondary).padding()
            }
            ForEach(entries.indices,id:\.self) { index in
                let entry = entries[index]
                HStack {
                    if tab != "每日明细" {
                        Text(String(format:"%02d",index+1)).foregroundColor(index < 3 ? mint : .secondary)
                            .monospacedDigit().frame(width:30)
                    }
                    Text(entry.name).fontWeight(.medium).lineLimit(1)
                    if !entry.artist.isEmpty { Text(entry.artist).lineLimit(1).foregroundColor(.secondary) }
                    Spacer()
                    Text(duration(entry.seconds)).monospacedDigit().foregroundColor(mint)
                }.padding(.horizontal,10).padding(.vertical,6)
            }
        }
    }

    private func duration(_ seconds:Double) -> String {
        if seconds > 0 && seconds < 1 { return "< 1 秒" }
        let n = Int(max(0,min(seconds,366*86400)))
        if n >= 3600 { return "\(n/3600) 小时 \(n/60%60) 分" }
        if n >= 60 { return "\(n/60) 分 \(n%60) 秒" }
        return "\(n) 秒"
    }

    private func summary(_ name:String,_ value:String) -> some View {
        VStack(alignment:.leading,spacing:6) {
            Text(name).foregroundColor(.secondary).font(.caption)
            Text(value).font(.title3.bold()).foregroundColor(mint).lineLimit(1).minimumScaleFactor(0.7)
        }.padding(12).frame(maxWidth:.infinity,alignment:.leading).background(panel,in:RoundedRectangle(cornerRadius:12))
    }

    private func refresh() {
        history = player.listening.history
        now = Date()
    }

    private func clear() {
        let alert = NSAlert()
        alert.messageText = "清空所有年份的听歌记录？"
        alert.informativeText = "同时清除最近播放和播放次数，无法撤销。歌曲、收藏、歌单和歌词都会保留。"
        alert.addButton(withTitle:"取消")
        alert.addButton(withTitle:"清空记录")
        if alert.runModal() == .alertSecondButtonReturn {
            player.clearListening()
            year = currentYear
            refresh()
        }
    }
}
