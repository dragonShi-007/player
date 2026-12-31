import AppKit
import AVFoundation
import QuartzCore
import SwiftUI

private struct CameraPreview: NSViewRepresentable {
    let preview: AVCaptureVideoPreviewLayer

    func makeNSView(context:Context) -> NSView {
        let view = NSView()
        // AppKit owns only the container. The recorder can remove its sublayer
        // before stopping capture, independently of the sheet animation.
        let container = CALayer()
        preview.autoresizingMask = [.layerWidthSizable, .layerHeightSizable]
        container.addSublayer(preview)
        view.layer = container
        view.wantsLayer = true
        return view
    }

    func updateNSView(_ view:NSView,context:Context) {}
}

@MainActor
struct CameraSheet: View {
    @ObservedObject var recorder: CameraRecorder
    private var phase: Recording.Phase { recorder.take.phase }
    private var canClose: Bool { !recorder.take.capturing && phase != .saving }

    var body: some View {
        VStack(spacing:18) {
            HStack {
                Image(systemName:"video.fill").foregroundColor(mint)
                Text("摄像头录像").font(.title2.bold())
                Spacer()
                Label("普通视频库",systemImage:"film").font(.caption).foregroundColor(.secondary)
                Button { recorder.finishAndClose() } label: {
                    Image(systemName:"xmark").frame(width:26,height:26)
                        .background(panel,in:Circle())
                }.buttonStyle(.plain).disabled(!canClose).keyboardShortcut(.cancelAction).help("关闭录像")
            }
            ZStack {
                Color.black
                switch phase {
                case .preview, .starting, .recording, .stopping:
                    if let layer = recorder.previewLayer { CameraPreview(preview:layer) }
                    status
                case .recovery: recovery
                case .failed: failure
                case .preparing: ProgressView("正在准备摄像头与麦克风…")
                case .saving, .closed: EmptyView()
                }
            }.frame(width:624,height:351).clipShape(RoundedRectangle(cornerRadius:16))
            HStack(spacing:14) {
                if phase == .preview || recorder.take.capturing {
                    VStack(alignment:.leading,spacing:6) {
                        Label(recorder.camera,systemImage:"video")
                        Label(recorder.microphone,systemImage:"mic")
                    }.font(.callout).lineLimit(1).foregroundColor(.secondary)
                } else {
                    Text(phase == .recovery ? "之前有录像未入库，可先重试或录制新视频。" : "录像文件保存在本机，停止后自动加入普通视频库。")
                        .font(.callout).foregroundColor(.secondary)
                }
                Spacer()
                if phase == .recovery {
                    Button("新录像") { recorder.preview() }.controlSize(.large)
                } else if phase == .preview || recorder.take.capturing {
                    let active = recorder.take.capturing
                    Button {
                        if active { recorder.stop() } else { recorder.start() }
                    } label: {
                        Label(active ? "停止并保存" : "开始录像",systemImage:active ? "stop.fill" : "record.circle")
                            .font(.system(size:14,weight:.semibold)).foregroundColor(.white)
                            .padding(.horizontal,18).padding(.vertical,11)
                            .background(Color(red:0.81,green:0.16,blue:0.22),in:Capsule())
                    }.buttonStyle(.plain).disabled(phase == .stopping)
                }
            }.frame(height:44)
        }.padding(24).background(ink).preferredColorScheme(.dark).accentColor(mint)
            .interactiveDismissDisabled(true)
    }

    private var status: some View {
        HStack(spacing:7) {
            Circle().fill(phase == .preview ? mint : Color.red).frame(width:8,height:8)
            if phase == .preview { Text("预览 · 尚未录像") }
            else if phase == .stopping { Text("正在结束录像…") }
            else if let start = recorder.take.started {
                TimelineView(.periodic(from:start,by:1)) { context in
                    Text("录像中  " + clockText(context.date.timeIntervalSince(start))).monospacedDigit()
                }
            } else { Text("正在开始…") }
        }.font(.callout.weight(.semibold)).padding(.horizontal,12).padding(.vertical,7)
            .background(Color.black.opacity(0.62),in:Capsule()).padding(14)
            .frame(maxWidth:.infinity,maxHeight:.infinity,alignment:.topLeading)
    }

    private var recovery: some View {
        ScrollView {
            LazyVStack(spacing:10) {
                ForEach(recorder.pending,id:\.self) { file in
                    HStack {
                        Image(systemName:"film").foregroundColor(mint)
                        Text(file.lastPathComponent).lineLimit(1)
                        Spacer()
                        reveal(file)
                        Button("重试入库") { recorder.recover(file) }
                    }.padding(12).background(panel,in:RoundedRectangle(cornerRadius:10))
                }
            }.padding(16)
        }
    }

    private var failure: some View {
        VStack(spacing:15) {
            Image(systemName:"exclamationmark.triangle").font(.largeTitle).foregroundColor(.orange)
            Text(recorder.problem).multilineTextAlignment(.center).textSelection(.enabled)
            if let file = recorder.take.file, FileManager.default.fileExists(atPath:file.path) {
                Text("文件已保留在本机。下次打开录像时也可以重试。").foregroundColor(.secondary)
                HStack {
                    reveal(file)
                    Button("重试入库") { recorder.recover(file) }
                }
            }
        }.padding(32)
    }

    private func reveal(_ file:URL) -> some View {
        Button("在访达中显示") { NSWorkspace.shared.activateFileViewerSelecting([file]) }
    }
}
