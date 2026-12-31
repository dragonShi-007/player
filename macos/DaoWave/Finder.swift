import AppKit
import SwiftUI

@MainActor
final class FinderHost: NSView {
    var receive: (([URL]) -> Void)?
    private let player: Player

    init(_ player:Player) {
        self.player = player
        super.init(frame:.zero)
        let root = NSHostingView(rootView:RootView(player:player))
        root.frame = bounds
        root.autoresizingMask = [.width,.height]
        addSubview(root)
        registerForDraggedTypes([.fileURL])
    }
    required init?(coder:NSCoder) { return nil }

    override func draggingEntered(_ sender:NSDraggingInfo) -> NSDragOperation {
        guard player.section != .vault, !player.settingsPresented, !player.editorPresented,
              sender.draggingPasteboard.availableType(from:[.fileURL]) != nil else { return [] }
        return .copy
    }
    override func performDragOperation(_ sender:NSDraggingInfo) -> Bool {
        guard player.section != .vault,
              let urls = sender.draggingPasteboard.readObjects(forClasses:[NSURL.self],
                    options:[.urlReadingFileURLsOnly:true]) as? [URL], !urls.isEmpty else { return false }
        receive?(urls)
        return true
    }
}

@MainActor
extension Player {
    func openFinderFiles(_ urls:[URL]) {
        guard camera == nil, !busy, !settingsPresented, !editorPresented else {
            message = "请完成当前操作后再打开文件。"
            return
        }
        if immersive || musicFocus { dock.window?.toggleFullScreen(nil) }
        if section == .vault { select(.video) }
        showTranscript = false
        let snapshot = section
        let excluded = libraryRoots + [data.path]
        var known = [String:String]()
        for video in videos where !video.row.flag("missing") { known[video.row.string("path")] = video.id }
        let paths = known
        message = "正在检查所选媒体…"
        DispatchQueue.global(qos:.userInitiated).async {
            let result = FinderMedia.scan(urls,excluding:excluded,known:paths)
            DispatchQueue.main.async {
                guard self.section == snapshot, self.camera == nil, !self.busy, !self.settingsPresented, !self.editorPresented,
                      self.dock.window?.isVisible == true else { return }
                self.acceptFinderFiles(result)
            }
        }
    }

    private func acceptFinderFiles(_ files:FinderMedia) {
        guard files.count > 0 else { message = "未找到可打开的音视频，请检查文件类型和读取权限。"; return }
        guard files.count <= FinderMedia.limit else { message = "每次最多打开 1000 个文件，请分批选择。"; return }
        message = ""
        if !files.video.isEmpty {
            let prompt = NSAlert()
            prompt.messageText = "移入 \(files.video.count) 部视频？"
            let example = files.video.prefix(3).map(\.lastPathComponent).joined(separator:"\n")
            prompt.informativeText = example + (files.video.count > 3 ? "\n…" : "")
                + "\n\n通过解码验证后，原文件会从当前位置移到普通视频库。重复或失败的文件会保留在原处。"
                + (files.music.isEmpty ? "" : "\n同时添加 \(files.music.count) 首歌曲，仅记录位置。")
            prompt.addButton(withTitle:"移入视频库")
            prompt.addButton(withTitle:"取消")
            guard prompt.runModal() == .alertFirstButtonReturn, section != .vault else { return }
        }
        let audioOnly = files.video.isEmpty && files.existing.isEmpty
        select(audioOnly ? .music : .video)
        search = ""
        if !files.music.isEmpty { linkMusic(files.music,playFirst:audioOnly) }
        let queue = files.existing.compactMap { id in videos.first { $0.id == id && !$0.row.flag("missing") } }
        if let first = queue.first { play(first,queue:queue) }
        if !files.video.isEmpty { importVideos(files.video,autoplay:files.video.count == 1 && queue.isEmpty) }
    }
}
