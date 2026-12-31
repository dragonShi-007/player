import AppKit
import Carbon.HIToolbox
import Combine
import UserNotifications

private let shortcutSignature: OSType = 0x44616F57 // DaoW

// Register only the requested combinations. No keyboard event monitor or
// Accessibility permission, and no partially registered set after a conflict.
@MainActor
private final class GlobalKeys {
    private var handler: EventHandlerRef?
    private var registrations = [EventHotKeyRef]()
    private static weak var owner: DesktopServices?

    func install(_ owner:DesktopServices) -> Bool {
        remove()
        var event = EventTypeSpec(eventClass:OSType(kEventClassKeyboard),eventKind:UInt32(kEventHotKeyPressed))
        let status = InstallEventHandler(GetApplicationEventTarget(), { _, event, _ in
            var key = EventHotKeyID(signature:0,id:0)
            guard let event = event,
                  GetEventParameter(event,EventParamName(kEventParamDirectObject),EventParamType(typeEventHotKeyID),
                                    nil,numericCast(MemoryLayout<EventHotKeyID>.size),nil,&key) == noErr,
                  key.signature == shortcutSignature, let action = DesktopAction(rawValue:key.id)
            else { return OSStatus(eventNotHandledErr) }
            DispatchQueue.main.async { GlobalKeys.owner?.perform(action) }
            return noErr
        },1,&event,nil,&handler)
        guard status == noErr else { return false }
        let codes: [(DesktopAction,Int)] = [(.toggle,Int(kVK_Space)),(.previous,Int(kVK_LeftArrow)),(.next,Int(kVK_RightArrow)),
            (.quieter,Int(kVK_DownArrow)),(.louder,Int(kVK_UpArrow)),(.restore,Int(kVK_ANSI_D))]
        for (action,code) in codes {
            var ref: EventHotKeyRef?
            let id = EventHotKeyID(signature:shortcutSignature,id:action.rawValue)
            guard RegisterEventHotKey(UInt32(code),UInt32(controlKey | optionKey | cmdKey),id,
                                      GetApplicationEventTarget(),0,&ref) == noErr, let ref = ref else {
                remove()
                return false
            }
            registrations.append(ref)
        }
        Self.owner = owner
        return true
    }

    func remove() {
        Self.owner = nil
        for ref in registrations { UnregisterEventHotKey(ref) }
        registrations.removeAll()
        if let old = handler { RemoveEventHandler(old) }
        handler = nil
    }
}

@MainActor
final class DesktopServices: NSObject, ObservableObject, NSMenuDelegate, UNUserNotificationCenterDelegate {
    private let defaults = UserDefaults.standard
    private let keys = GlobalKeys()
    private var status: NSStatusItem?
    private weak var player: Player?
    private var summary = TaskSummary()
    private var notice: DispatchWorkItem?
    private var pendingPermission = false
    @Published private(set) var keyboard = false
    @Published private(set) var notifications = false
    @Published private(set) var feedback = ""
    @Published var keepPlaying = UserDefaults.standard.object(forKey:"DaoWave.keepPlaying") as? Bool ?? true {
        didSet { defaults.set(keepPlaying,forKey:"DaoWave.keepPlaying") }
    }
    @Published var systemPicture = UserDefaults.standard.bool(forKey:"DaoWave.systemPicture") {
        didSet { defaults.set(systemPicture,forKey:"DaoWave.systemPicture") }
    }

    func start(_ player:Player) {
        self.player = player
        let item = NSStatusBar.system.statusItem(withLength:NSStatusItem.squareLength)
        let icon = NSImage(systemSymbolName:"waveform.circle.fill",accessibilityDescription:"DaoWave")
        icon?.isTemplate = true
        item.button?.image = icon
        item.button?.toolTip = "DaoWave"
        let menu = NSMenu()
        menu.autoenablesItems = false
        menu.delegate = self
        item.menu = menu
        status = item
        if defaults.bool(forKey:"DaoWave.globalKeys") { setKeyboard(true) }
        UNUserNotificationCenter.current().delegate = self
        notifications = defaults.bool(forKey:"DaoWave.notifications")
    }

    func stop() {
        player = nil
        keys.remove()
        cancelNotice()
        if let status = status { NSStatusBar.system.removeStatusItem(status) }
        status = nil
        UNUserNotificationCenter.current().delegate = nil
    }

    func setKeyboard(_ on:Bool) {
        if !on { keys.remove() }
        keyboard = on && keys.install(self)
        defaults.set(keyboard,forKey:"DaoWave.globalKeys")
        feedback = on && !keyboard ? "快捷键已被占用或注册失败，已释放全部组合键。" : ""
    }

    private func available(_ action:DesktopAction, _ p:Player) -> Bool {
        guard action.allowed(p.playing,section:p.section,blocked:p.busy || p.editorPresented) else { return false }
        if action == .previous { return p.canAdvance(-1) }
        if action == .next { return p.canAdvance(1) }
        return true
    }

    func perform(_ action:DesktopAction) {
        guard let p = player, available(action,p) else { return }
        switch action {
        case .restore: p.floating?.returnToMain()
        case .toggle: p.control("pause",!p.paused)
        case .previous: p.advance(-1)
        case .next: p.advance(1)
        case .quieter: p.setVolume(p.volume - 0.05)
        case .louder: p.setVolume(p.volume + 0.05)
        }
    }

    func menuNeedsUpdate(_ menu:NSMenu) {
        menu.removeAllItems()
        guard let p = player else { return }
        func add(_ title:String,_ selector:Selector?, enabled:Bool = true, tag:Int = 0) {
            let row = menu.addItem(withTitle:title,action:selector,keyEquivalent:"")
            row.target = self
            row.tag = tag
            row.isEnabled = enabled
        }
        let media = p.section != .vault && p.playing?.isPublic == true ? p.playing : nil
        add(String((media?.title ?? "DaoWave").prefix(42)),nil,enabled:false)
        for action in DesktopAction.allCases {
            if action == .restore { menu.addItem(.separator()) }
            let label = action == .toggle && media != nil ? (p.paused ? "继续播放" : "暂停") : action.title
            add(label,#selector(handle(_:)),enabled:available(action,p),tag:Int(action.rawValue))
        }
        if media?.kind == "music" {
            add("迷你播放器",#selector(mini))
            if p.lyricsVisible {
                add(p.lyricsPassThrough ? "解除歌词鼠标穿透" : "开启歌词鼠标穿透",#selector(passLyrics))
            }
            add(p.lyricsVisible ? "隐藏桌面歌词" : "显示桌面歌词",#selector(lyrics))
        } else if media?.kind == "video" {
            add(p.picture ? "收回画中画" : "画中画",#selector(picture))
        }
        add("后台任务  \(p.task.rows("jobs").count)",#selector(tasks))
        add("系统设置…",#selector(settings))
        menu.addItem(.separator())
        add("退出 DaoWave",#selector(quit))
    }
    func menuDidClose(_ menu:NSMenu) {
        // Let AppKit dispatch the selected item before discarding its title.
        DispatchQueue.main.async { menu.removeAllItems() }
    }
    @objc private func handle(_ item:NSMenuItem) {
        if let action = DesktopAction(rawValue:UInt32(item.tag)) { perform(action) }
    }
    @objc private func mini() { player?.floating?.showMini() }
    @objc private func passLyrics() { player?.lyricsPassThrough.toggle() }
    @objc private func lyrics() { player?.floating?.toggleLyrics() }
    @objc private func picture() { player?.floating?.togglePicture() }
    @objc private func settings() { player?.showSettings(.desktop) }
    @objc private func quit() { NSApp.terminate(nil) }
    @objc private func tasks() {
        guard let p = player else { return }
        p.floating?.returnToMain()
        guard !p.editorPresented, !p.settingsPresented else { return }
        if p.immersive || p.musicFocus { p.dock.window?.toggleFullScreen(nil) }
        p.showTranscript = false
        p.select(.ai)
        p.modelTab = 2
        p.taskState()
    }

    func setNotifications(_ on:Bool) {
        feedback = ""
        let center = UNUserNotificationCenter.current()
        if !on {
            pendingPermission = false
            notifications = false
            defaults.set(false,forKey:"DaoWave.notifications")
            cancelNotice()
            center.removeDeliveredNotifications(withIdentifiers:["DaoWave.tasks"])
            return
        }
        guard !pendingPermission else { return }
        pendingPermission = true
        center.requestAuthorization(options:[.alert]) { [weak self] granted,_ in
            DispatchQueue.main.async {
                guard let self = self, self.pendingPermission else { return }
                self.pendingPermission = false
                self.notifications = granted
                self.defaults.set(granted,forKey:"DaoWave.notifications")
                if !granted { self.feedback = "请在 macOS 系统设置的「通知」中允许 DaoWave 发送提醒。" }
            }
        }
    }

    func cancelNotice() {
        notice?.cancel()
        notice = nil
        summary = TaskSummary()
    }

    func finished(from old:Object,to new:Object) {
        guard let p = player, p.section != .vault else { return }
        let window = p.dock.window
        guard !NSApp.isActive || window?.isVisible != true || window?.isMiniaturized == true else { return }
        summary.record(from:old,to:new)
        guard summary.body != nil, notice == nil else { return }
        let work = DispatchWorkItem { [weak self] in
            guard let self = self, let p = self.player, let body = self.summary.body else { return }
            self.cancelNotice()
            guard p.section != .vault else { return }
            guard self.notifications else { NSApp.requestUserAttention(.informationalRequest); return }
            let content = UNMutableNotificationContent()
            content.title = "DaoWave · 后台任务"
            content.body = body
            let request = UNNotificationRequest(identifier:"DaoWave.tasks",content:content,trigger:nil)
            UNUserNotificationCenter.current().add(request) { error in
                if error != nil { DispatchQueue.main.async { NSApp.requestUserAttention(.informationalRequest) } }
            }
        }
        notice = work
        DispatchQueue.main.asyncAfter(deadline:.now()+1.5,execute:work)
    }

    nonisolated func userNotificationCenter(_ center:UNUserNotificationCenter, didReceive response:UNNotificationResponse,
                                            withCompletionHandler done:@escaping () -> Void) {
        if response.notification.request.identifier == "DaoWave.tasks",
           response.actionIdentifier == UNNotificationDefaultActionIdentifier {
            DispatchQueue.main.async { [weak self] in self?.tasks() }
        }
        done()
    }
    nonisolated func userNotificationCenter(_ center:UNUserNotificationCenter, willPresent notification:UNNotification,
                                            withCompletionHandler done:@escaping (UNNotificationPresentationOptions) -> Void) {
        DispatchQueue.main.async { [weak self] in
            done(self?.player?.section == .vault ? [] : [.banner])
        }
    }
}
