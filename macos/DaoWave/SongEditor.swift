import AppKit
import ImageIO
import SwiftUI

extension Artwork {
    // Work from file bytes, never from a remote reference or its metadata.
    static func thumbnail(_ url:URL, pixels:Int) -> CGImage? {
        guard url.isFileURL, let attributes = try? url.resourceValues(
            forKeys:[.fileSizeKey,.isRegularFileKey,.isSymbolicLinkKey]),
            attributes.isRegularFile == true, attributes.isSymbolicLink == false,
            let length = attributes.fileSize, length <= 24 << 20,
            let bytes = try? Data(contentsOf:url,options:.mappedIfSafe), bytes.count <= 24 << 20,
            let src = CGImageSourceCreateWithData(bytes as CFData,nil),
            let type = CGImageSourceGetType(src),
            ["public.jpeg","public.png","public.heic","public.heif"].contains(type as String) else { return nil }
        let options: [CFString:Any] = [kCGImageSourceCreateThumbnailFromImageAlways:true,
            kCGImageSourceThumbnailMaxPixelSize:pixels,kCGImageSourceCreateThumbnailWithTransform:true]
        return CGImageSourceCreateThumbnailAtIndex(src,0,options as CFDictionary)
    }

    static func publish(_ image:CGImage,in root:URL) throws -> UUID {
        let id = UUID()
        let url = SongProfile.artwork(id,in:root)
        let dir = url.deletingLastPathComponent()
        let fs = FileManager.default
        for component in [dir.deletingLastPathComponent(),dir] {
            try fs.createDirectory(at:component,withIntermediateDirectories:true)
            guard try component.resourceValues(forKeys:[.isSymbolicLinkKey]).isSymbolicLink == false else {
                throw CocoaError(.fileWriteNoPermission)
            }
        }
        let data = NSMutableData()
        guard let writer = CGImageDestinationCreateWithData(data,"public.jpeg" as CFString,1,nil) else {
            throw CocoaError(.fileWriteUnknown)
        }
        CGImageDestinationAddImage(writer,image,[kCGImageDestinationLossyCompressionQuality:0.86] as CFDictionary)
        guard CGImageDestinationFinalize(writer), data.length <= 4 << 20 else { throw CocoaError(.fileWriteUnknown) }
        try (data as Data).write(to:url,options:.atomic)
        return id
    }
}

@MainActor
struct SongEditor: View {
    @ObservedObject var player: Player
    let item: Media
    @Environment(\.dismiss) private var dismiss
    @State private var tags: SongTags
    @State private var preview: CGImage?
    @State private var original = false
    @State private var album = false
    @State private var working = false
    @State private var message = ""

    init(player:Player,item:Media) {
        self.player = player
        self.item = item
        _tags = State(initialValue:SongTags(item))
    }

    var body: some View {
        VStack(alignment:.leading,spacing:20) {
            Text("歌曲信息").font(.title2.bold())
            HStack(alignment:.top,spacing:24) {
                VStack(spacing:12) {
                    Group {
                        if let image = preview {
                            Image(decorative:image,scale:1).resizable().scaledToFill()
                        } else if original { Image(systemName:"music.note").font(.largeTitle).foregroundColor(mint) }
                        else { LibraryArt(item:item,size:148) }
                    }.frame(width:148,height:148).background(panel).clipShape(RoundedRectangle(cornerRadius:16))
                    Button("选择本地封面…") { choose() }
                    Button("使用内嵌封面") { preview = nil; original = true }
                    if !item.album.isEmpty {
                        Toggle("封面应用到整张专辑",isOn:$album).font(.caption)
                    }
                }
                Form {
                    TextField("曲名",text:$tags.title)
                    TextField("歌手",text:$tags.artist)
                    TextField("专辑",text:$tags.album)
                    TextField("专辑歌手",text:$tags.albumArtist)
                    Stepper("碟号  \(tags.disc)",value:$tags.disc,in:0...999)
                    Stepper("曲序  \(tags.number)",value:$tags.number,in:0...9999)
                }.textFieldStyle(.roundedBorder).frame(width:305)
            }
            Text(message.isEmpty ? "修改保存在本机曲库，音频文件保持原样。碟号或曲序为 0 表示未设置。" : message)
                .font(.caption).foregroundColor(message.isEmpty ? Color.secondary : Color.orange)
            HStack {
                Button("还原本曲资料") { player.saveTags(item,tags:nil,artwork:nil,album:false); dismiss() }
                Spacer()
                if working { ProgressView().controlSize(.small) }
                Button("取消") { dismiss() }.keyboardShortcut(.cancelAction)
                Button("保存") { save() }.keyboardShortcut(.defaultAction).disabled(!tags.valid)
            }
        }.padding(26).disabled(working).interactiveDismissDisabled(working).preferredColorScheme(.dark)
    }

    private func choose() {
        let open = NSOpenPanel()
        open.allowedFileTypes = ["jpg","jpeg","png","heic","heif"]
        guard open.runModal() == .OK, let url = open.url else { return }
        working = true
        Task {
            let image = await Task.detached { Artwork.thumbnail(url,pixels:1200) }.value
            working = false
            guard let image = image else { message = "请选择 24 MB 以内的 JPEG、PNG 或 HEIC 图片。"; return }
            preview = image
            original = false
            message = ""
        }
    }

    private func save() {
        let root = player.data
        working = true
        Task {
            defer { working = false }
            do {
                var id = original ? nil : player.picks.profile(item.id).cover
                if let image = preview {
                    id = try await Task.detached { try Artwork.publish(image,in:root) }.value
                }
                let edits = tags == SongTags(item) ? player.picks.profile(item.id).tags : tags
                player.saveTags(item,tags:edits,artwork:id,album:album && (original || id != nil))
                dismiss()
            } catch { message = "无法保存封面，请检查可用空间和目录权限。" }
        }
    }
}
