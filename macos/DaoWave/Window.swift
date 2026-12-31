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

// Only the main playback window owns unmodified arrows. Let AppKit handle
// text selection, focused controls, sheets and modified shortcuts as usual.
@MainActor
private final class PlaybackWindow: NSWindow {
    weak var player: Player?

    override func sendEvent(_ event:NSEvent) {
        if event.type == .keyDown, let key = event.specialKey, key == .leftArrow || key == .rightArrow,
           event.modifierFlags.intersection([.shift,.control,.option,.command]).isEmpty,
           isKeyWindow, attachedSheet == nil, !(firstResponder is NSText), !(firstResponder is NSControl),
           let player = player, player.acceptsVideoInput {
            player.revealControls()
            player.skip(key == .leftArrow ? -1 : 1)
            return
        }
        super.sendEvent(event)
    }
}

@MainActor
final class Desktop: NSObject, NSApplicationDelegate, NSWindowDelegate {
    private let player = Player()
    private let pressure = DispatchSource.makeMemoryPressureSource(eventMask:[.warning,.critical],queue:.main)
    private var window: PlaybackWindow!
    private var closing = false
    private var ready = false
    private var pendingFiles = [URL]()
    private var hideAfterFullscreen = false
    private var floating: FloatingPlayers!

    func applicationDidFinishLaunching(_ notification: Notification) {
        pressure.setEventHandler { [weak self] in
            Task { @MainActor [weak self] in
                PosterCache.shared.clear()
                LibraryArt.clearCache()
                self?.player.groups.clear()
                self?.player.videoListing.clear()
            }
        }
        pressure.resume()
        let appMenu = NSMenu(title:"DaoWave")
        appMenu.addItem(withTitle:"关于 DaoWave", action:#selector(NSApplication.orderFrontStandardAboutPanel(_:)), keyEquivalent:"")
        appMenu.addItem(withTitle:"系统设置…",action:#selector(settings),keyEquivalent:",").target = self
        appMenu.addItem(.separator())
        appMenu.addItem(withTitle:"隐藏 DaoWave", action:#selector(NSApplication.hide(_:)), keyEquivalent:"h")
        appMenu.addItem(withTitle:"退出 DaoWave", action:#selector(NSApplication.terminate(_:)), keyEquivalent:"q")
        let file = NSMenu(title:"媒体")
        file.addItem(withTitle:"关闭窗口",action:#selector(NSWindow.performClose(_:)),keyEquivalent:"w")
        file.addItem(.separator())
        file.addItem(withTitle:"移入视频库…", action:#selector(importVideo), keyEquivalent:"o").target = self
        file.addItem(withTitle:"添加音乐…", action:#selector(importMusic), keyEquivalent:"m").target = self
        file.addItem(withTitle:"锁定隐私库", action:#selector(lock), keyEquivalent:"l").target = self
        file.addItem(.separator())
        file.addItem(withTitle:"切换播放队列",action:#selector(toggleQueue),keyEquivalent:"k").target = self
        file.addItem(withTitle:"迷你播放器",action:#selector(showMini),keyEquivalent:"j").target = self
        file.addItem(withTitle:"显示主窗口",action:#selector(showMain),keyEquivalent:"1").target = self
        let pass = file.addItem(withTitle:"切换桌面歌词鼠标穿透",action:#selector(passLyrics),keyEquivalent:"y")
        pass.keyEquivalentModifierMask = [.command,.shift]
        pass.target = self
        file.addItem(withTitle:"切换桌面歌词",action:#selector(showLyrics),keyEquivalent:"y").target = self
        file.addItem(withTitle:"切换视频画中画",action:#selector(togglePicture),keyEquivalent:"p").target = self
        file.addItem(.separator())
        file.addItem(withTitle:"标记 A / B 或结束循环",action:#selector(mark),keyEquivalent:"b").target = self
        file.addItem(withTitle:"静音或恢复",action:#selector(mute),keyEquivalent:"u").target = self
        let edit = NSMenu(title:"编辑")
        edit.addItem(withTitle:"剪切", action:#selector(NSText.cut(_:)), keyEquivalent:"x")
        edit.addItem(withTitle:"复制", action:#selector(NSText.copy(_:)), keyEquivalent:"c")
        edit.addItem(withTitle:"粘贴", action:#selector(NSText.paste(_:)), keyEquivalent:"v")
        edit.addItem(withTitle:"全选", action:#selector(NSText.selectAll(_:)), keyEquivalent:"a")
        let menu = NSMenu()
        for submenu in [appMenu, file, edit] {
            let item = NSMenuItem(title:submenu.title, action:nil, keyEquivalent:"")
            item.submenu = submenu
            menu.addItem(item)
        }
        NSApp.mainMenu = menu
        window = PlaybackWindow(contentRect:NSRect(x:0,y:0,width:1190,height:754),
                                styleMask:[.titled,.resizable,.miniaturizable,.closable], backing:.buffered, defer:false)
        window.player = player
        window.title = "DaoWave"
        window.titlebarAppearsTransparent = true
        window.appearance = NSAppearance(named:.darkAqua)
        window.isReleasedWhenClosed = false
        window.collectionBehavior = [.fullScreenPrimary]
        window.delegate = self
        let host = FinderHost(player)
        host.receive = { [weak self] urls in self?.receive(urls) }
        window.contentView = host
        window.contentMinSize = NSSize(width:940,height:580)
        window.center()
        window.setFrameAutosaveName("DaoWave.Native")
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps:true)
        NSWorkspace.shared.notificationCenter.addObserver(self, selector:#selector(screenSleep(_:)),
            name:NSWorkspace.screensDidSleepNotification, object:nil)
        floating = FloatingPlayers(main:window,player:player)
        player.floating = floating
        NSWorkspace.shared.notificationCenter.addObserver(self,selector:#selector(screenSleep(_:)),
            name:NSWorkspace.sessionDidResignActiveNotification,object:nil)
        NSWorkspace.shared.notificationCenter.addObserver(self,selector:#selector(changedApplication(_:)),
            name:NSWorkspace.didActivateApplicationNotification,object:nil)
        player.desktop.start(player)
        player.start { [weak self] in
            guard let self = self else { return }
            self.ready = true
            let files = self.pendingFiles
            self.pendingFiles.removeAll()
            self.receive(files)
        }
    }

    func application(_ application:NSApplication,open urls:[URL]) { receive(urls) }
    private func receive(_ urls:[URL]) {
        guard !closing, !urls.isEmpty else { return }
        guard ready else { pendingFiles += urls; return }
        showMain()
        player.openFinderFiles(urls)
    }
    @objc private func settings() { player.showSettings() }
    @objc private func mark() { if !player.editorPresented { player.markLoop() } }
    @objc private func mute() { if player.playing != nil { player.mute() } }
    @objc private func toggleQueue() {
        guard player.playing?.kind == "music", !player.settingsPresented else { return }
        showMain()
        player.toggleQueue()
    }
    @objc private func togglePicture() { floating?.togglePicture() }
    @objc private func showMini() { floating?.showMini() }
    @objc private func showMain() {
        hideAfterFullscreen = false
        floating?.returnToMain()
    }
    @objc private func passLyrics() { if player.lyricsVisible { player.lyricsPassThrough.toggle() } }
    @objc private func showLyrics() { floating?.toggleLyrics() }
    func windowDidChangeOcclusionState(_ notification:Notification) {
        guard let window = window else { return }
        player.stageVisible = window.occlusionState.contains(.visible)
    }
    func windowDidEnterFullScreen(_ notification: Notification) {
        player.fullscreen = true
        player.revealControls()
    }
    func windowDidExitFullScreen(_ notification: Notification) {
        player.fullscreen = false
        player.revealControls()
        floating?.didExitFullscreen()
        if hideAfterFullscreen { hideAfterFullscreen = false; window.orderOut(nil) }
    }
    func applicationShouldHandleReopen(_ sender:NSApplication,hasVisibleWindows flag:Bool) -> Bool {
        showMain()
        return false
    }
    @objc private func importVideo() { showMain(); player.pick(musicOnly:false) }
    @objc private func importMusic() { showMain(); player.pick(musicOnly:true) }
    @objc private func lock() { if !closing { player.lock() } }
    @objc private func changedApplication(_ notification:Notification) {
        guard player.biometry.authenticating,
              let other = notification.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication,
              other.processIdentifier != ProcessInfo.processInfo.processIdentifier else { return }
        lock()
    }
    @objc private func screenSleep(_ notification: Notification) { stopCaptureAndLock() }
    private func stopCaptureAndLock() {
        player.camera?.finishAndClose()
        lock()
    }
    func applicationDidResignActive(_ notification: Notification) {
        // A Touch ID sheet can temporarily take focus on an already locked
        // vault. It cannot unlock until the app is frontmost again.
        if !player.unlocked && player.biometry.authenticating { return }
        lock()
    }
    func applicationWillHide(_ notification:Notification) { stopCaptureAndLock() }
    func windowWillMiniaturize(_ notification: Notification) { stopCaptureAndLock() }
    func windowShouldClose(_ sender: NSWindow) -> Bool {
        guard !closing, sender.attachedSheet == nil else { return false }
        guard player.desktop.keepPlaying else { NSApp.terminate(nil); return false }
        lock()
        if sender.styleMask.contains(.fullScreen) {
            hideAfterFullscreen = true
            sender.toggleFullScreen(nil)
        } else { sender.orderOut(nil) }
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
