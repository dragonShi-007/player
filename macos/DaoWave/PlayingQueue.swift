import SwiftUI
import UniformTypeIdentifiers

@MainActor
struct PlayingQueue: View {
    @ObservedObject var player: Player
    @State private var scope = UUID().uuidString

    var body: some View {
        let rows = player.musicQueue
        VStack(spacing:14) {
            HStack {
                Button { player.queueShown = false } label: { Image(systemName:"chevron.left") }
                    .buttonStyle(DaoButtonStyle(.tool)).help("返回")
                Text("播放队列").font(.headline)
                Text("\(rows.count)").font(.caption.monospacedDigit()).foregroundColor(mint)
                Spacer()
                Button("清空后续") { player.editQueue(.trim) }
                    .buttonStyle(DaoButtonStyle(.secondary)).controlSize(.small)
                    .disabled(rows.last?.id == player.playing?.id)
            }
            HStack {
                Menu(player.options.musicOrder.rawValue) {
                    ForEach(MusicOrder.allCases,id:\.self) { mode in
                        Button(mode.rawValue) { player.options.musicOrder = mode }
                    }
                }.frame(width:110)
                Spacer()
                Text("拖动右侧手柄排序").font(.caption).foregroundColor(.secondary)
            }
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(spacing:4) {
                        ForEach(Array(rows.enumerated()),id:\.element.id) { index,song in
                            QueueRow(player:player,song:song,index:index,scope:scope)
                                .id(song.id)
                        }
                    }
                }.onAppear {
                    if let current = player.playing?.id { proxy.scrollTo(current,anchor:.center) }
                }.onChange(of:player.playing?.id) { item in
                    if let item = item { proxy.scrollTo(item,anchor:.center) }
                }
            }
        }.padding(14).frame(minWidth:270,idealWidth:330,maxWidth:390,maxHeight:.infinity)
            .background(Color.black.opacity(0.36),in:RoundedRectangle(cornerRadius:18))
            .disabled(player.busy || player.editorPresented)
    }
}

@MainActor
private struct QueueRow: View {
    @ObservedObject var player: Player
    let song: Media
    let index: Int
    let scope: String
    @State private var target = false

    var body: some View {
        let current = player.playing?.id == song.id
        HStack(spacing:10) {
            Button { player.playQueued(song) } label: {
                HStack(spacing:10) {
                    LibraryArt(item:song,size:38)
                    VStack(alignment:.leading,spacing:5) {
                        Text(song.title).fontWeight(.medium).lineLimit(1)
                            .foregroundColor(current ? mint : .white)
                        Text(current ? (player.paused ? "已暂停" : "正在播放") :
                                player.upcoming?.id == song.id ? "下一首" : song.summary)
                            .font(.caption).foregroundColor(.secondary).lineLimit(1)
                    }
                    Spacer(minLength:0)
                }.contentShape(Rectangle())
            }.buttonStyle(DaoButtonStyle(.row)).disabled(current)
            if !current {
                Menu {
                    Button("下一首播放") { player.editQueue(.next(song)) }
                    Button("移到队尾") { player.editQueue(.append(song)) }
                    Button("移出队列") { player.editQueue(.remove(song.id)) }
                } label: { Image(systemName:"ellipsis") }.fixedSize()
            }
            Image(systemName:"line.3.horizontal").padding(5).contentShape(Rectangle())
                .accessibilityLabel("拖动排序")
                .onDrag {
                    // Only export a window-local nonce and position, never a path.
                    NSItemProvider(object:"\(scope)/\(player.queueRevision)/\(index)" as NSString)
                }
        }.padding(8)
            .background(current ? mint.opacity(0.12) : Color.clear,in:RoundedRectangle(cornerRadius:10))
            .overlay(RoundedRectangle(cornerRadius:10).stroke(target ? mint : .clear,lineWidth:1))
            .onDrop(of:[UTType.plainText],isTargeted:$target) { providers in
                guard let provider = providers.first, provider.canLoadObject(ofClass:NSString.self) else { return false }
                let destination = song.id
                provider.loadObject(ofClass:NSString.self) { value,_ in
                    guard let token = value as? String else { return }
                    DispatchQueue.main.async {
                        let parts = token.split(separator:"/")
                        guard parts.count == 3, String(parts[0]) == scope,
                              Int(parts[1]) == player.queueRevision, let i = Int(parts[2]),
                              player.musicQueue.indices.contains(i) else { return }
                        player.editQueue(.move(player.musicQueue[i].id,onto:destination))
                    }
                }
                return true
            }
    }
}
