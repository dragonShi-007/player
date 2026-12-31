import SwiftUI
import AppKit

@main
enum DaoWave {
    @MainActor static func main() {
        if CommandLine.arguments.contains("--check-bundled-audio") {
            if let error = Bridge.call(["op":"check"])["error"] as? String {
                FileHandle.standardError.write(Data((error + "\n").utf8))
                exit(1)
            }
            return
        }
        let app = NSApplication.shared
        let delegate = Desktop()
        app.setActivationPolicy(.regular)
        app.delegate = delegate
        withExtendedLifetime(delegate) { app.run() }
    }
}

@MainActor
final class Desktop: NSObject, NSApplicationDelegate, NSWindowDelegate {
    private let player = Player()
    private var window: NSWindow!
    private var closing = false

    func applicationDidFinishLaunching(_ notification: Notification) {
        let menu = NSMenu()
        let appMenu = NSMenu()
        menu.addItem(NSMenuItem()).submenu = appMenu
        appMenu.addItem(withTitle:"关于 DaoWave", action:#selector(NSApplication.orderFrontStandardAboutPanel(_:)), keyEquivalent:"")
        appMenu.addItem(.separator())
        appMenu.addItem(withTitle:"隐藏 DaoWave", action:#selector(NSApplication.hide(_:)), keyEquivalent:"h")
        appMenu.addItem(withTitle:"退出 DaoWave", action:#selector(NSApplication.terminate(_:)), keyEquivalent:"q")
        let file = NSMenu(title:"媒体")
        menu.addItem(NSMenuItem()).submenu = file
        file.addItem(withTitle:"移入视频库…", action:#selector(importVideo), keyEquivalent:"o").target = self
        file.addItem(withTitle:"添加音乐…", action:#selector(importMusic), keyEquivalent:"m").target = self
        file.addItem(withTitle:"锁定隐私库", action:#selector(lock), keyEquivalent:"l").target = self
        let edit = NSMenu(title:"编辑")
        menu.addItem(NSMenuItem()).submenu = edit
        edit.addItem(withTitle:"剪切", action:#selector(NSText.cut(_:)), keyEquivalent:"x")
        edit.addItem(withTitle:"复制", action:#selector(NSText.copy(_:)), keyEquivalent:"c")
        edit.addItem(withTitle:"粘贴", action:#selector(NSText.paste(_:)), keyEquivalent:"v")
        edit.addItem(withTitle:"全选", action:#selector(NSText.selectAll(_:)), keyEquivalent:"a")
        NSApp.mainMenu = menu
        window = NSWindow(contentRect:NSRect(x:0,y:0,width:1190,height:754),
                          styleMask:[.titled,.resizable,.miniaturizable,.closable], backing:.buffered, defer:false)
        window.title = "DaoWave"
        window.titlebarAppearsTransparent = true
        window.appearance = NSAppearance(named:.darkAqua)
        window.isReleasedWhenClosed = false
        window.collectionBehavior = [.fullScreenPrimary]
        window.delegate = self
        window.contentView = NSHostingView(rootView: RootView(player:player))
        window.contentMinSize = NSSize(width:940,height:580)
        window.center()
        window.setFrameAutosaveName("DaoWave.Native")
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps:true)
        NSWorkspace.shared.notificationCenter.addObserver(self, selector:#selector(screenSleep(_:)),
            name:NSWorkspace.screensDidSleepNotification, object:nil)
        player.start()
    }
    @objc private func importVideo() { player.pick(musicOnly:false) }
    @objc private func importMusic() { player.pick(musicOnly:true) }
    @objc private func lock() { if !closing { player.lock() } }
    @objc private func screenSleep(_ notification: Notification) { lock() }
    func applicationDidResignActive(_ notification: Notification) { lock() }
    func windowWillMiniaturize(_ notification: Notification) { lock() }
    func windowShouldClose(_ sender: NSWindow) -> Bool {
        NSApp.terminate(nil)
        return false
    }
    func applicationShouldTerminate(_ sender:NSApplication) -> NSApplication.TerminateReply {
        if !closing {
            closing = true
            player.shutdown { sender.reply(toApplicationShouldTerminate:true) }
        }
        return .terminateLater
    }
}
