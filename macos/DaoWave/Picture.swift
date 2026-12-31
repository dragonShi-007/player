import SwiftUI
import AppKit

// This panel temporarily hosts the existing mpv surface. Moving it does not
// seek, create another decoder or copy video frames via SwiftUI.
@MainActor
final class PicturePanel: NSObject, NSWindowDelegate {
    private let player: Player
    private let panel: NSPanel

    init(_ player:Player) {
        self.player = player
        panel = NSPanel(contentRect:NSRect(x:0,y:0,width:480,height:270),
                        styleMask:[.titled,.closable,.resizable,.nonactivatingPanel],
                        backing:.buffered,defer:false)
        super.init()
        panel.title = "DaoWave · 画中画"
        panel.backgroundColor = .black
        panel.appearance = NSAppearance(named:.darkAqua)
        panel.hidesOnDeactivate = false
        panel.isReleasedWhenClosed = false
        panel.level = .floating
        panel.collectionBehavior = [.canJoinAllSpaces,.fullScreenAuxiliary,.ignoresCycle]
        panel.contentMinSize = NSSize(width:312,height:176)
        panel.delegate = self
        panel.center()
        panel.setFrameAutosaveName("DaoWave.Picture")
    }

    func show() {
        guard player.playing?.kind == "video", !player.editorPresented, let host = panel.contentView else { return }
        player.attachCanvas(to:host)
        let overlay = NSHostingView(rootView:PictureControls(player:player).preferredColorScheme(.dark))
        overlay.frame = host.bounds
        overlay.autoresizingMask = [.width,.height]
        host.addSubview(overlay)
        panel.orderFrontRegardless()
        player.picture = true
    }
    func dismiss() {
        if player.canvas.superview === panel.contentView { player.attachCanvas(to:player.dock) }
        panel.orderOut(nil)
        panel.contentView?.subviews.forEach { $0.removeFromSuperview() }
        player.picture = false
    }
    func windowShouldClose(_ sender:NSWindow) -> Bool {
        player.floating?.closePicture()
        return false
    }
}

@MainActor
private struct PictureControls: View {
    @ObservedObject var player: Player
    @State private var hover = false
    var body: some View {
        VStack(spacing:8) {
            Spacer()
            if player.playing?.kind == "video", player.options.showCaptions, !player.line.isEmpty {
                Text(player.line).multilineTextAlignment(.center).font(.system(size:16,weight:.medium))
                    .lineLimit(4).minimumScaleFactor(0.65).padding(6).background(Color.black.opacity(player.options.captionOpacity),in:RoundedRectangle(cornerRadius:7))
            }
            if hover || player.paused {
                HStack(spacing:24) {
                    Button { player.control("seek",max(0,player.timeline.position-10)) } label: { Image(systemName:"gobackward.10") }
                    Button { player.control("pause",!player.paused) } label: { Image(systemName:player.paused ? "play.fill" : "pause.fill") }
                    Button { player.control("seek",min(player.duration,player.timeline.position+10)) } label: { Image(systemName:"goforward.10") }
                    Button { player.floating?.returnToMain() } label: { Image(systemName:"pip.exit") }.help("返回主窗口")
                }.buttonStyle(.plain).padding(10).background(Color.black.opacity(0.75),in:Capsule())
            }
        }.padding(12).frame(maxWidth:.infinity,maxHeight:.infinity).foregroundColor(.white)
            .contentShape(Rectangle()).onHover { hover = $0 }
    }
}
