import SwiftUI
import AppKit
import AVKit
import CoreAudio

@MainActor
struct DesktopSettings: View {
    @ObservedObject var desktop: DesktopServices
    var body: some View {
        VStack(alignment:.leading,spacing:14) {
            Label("菜单栏与后台播放",systemImage:"menubar.rectangle").font(.headline)
            Toggle("关闭主窗口后继续播放和处理任务",isOn:$desktop.keepPlaying)
            Text("点菜单栏的波形图标可控制播放或恢复窗口。⌘Q 完全退出。隐私库在关窗时始终锁定。")
                .font(.caption).foregroundColor(.secondary).fixedSize(horizontal:false,vertical:true)
            Toggle("后台任务完成或失败时发送系统通知",isOn:Binding(
                get:{ desktop.notifications },set:{ desktop.setNotifications($0) }))
            Text("通知仅显示任务数量，点击可查看队列。").font(.caption).foregroundColor(.secondary)
            Divider()
            Toggle("使用系统画中画",isOn:$desktop.systemPicture)
                .disabled(!AVPictureInPictureController.isPictureInPictureSupported())
            Text("下次打开普通视频后按 ⌘P 使用。系统模式通过内存传递画面，可能增加耗电。不可用时自动使用应用浮窗。")
                .font(.caption).foregroundColor(.secondary).fixedSize(horizontal:false,vertical:true)
            Divider()
            Toggle("启用全局快捷键",isOn:Binding(get:{ desktop.keyboard },set:{ desktop.setKeyboard($0) }))
            ForEach(DesktopAction.allCases,id:\.rawValue) { action in
                HStack {
                    Text(action.title)
                    Spacer()
                    Text("⌃  ⌥  ⌘  " + action.shortcut).font(.body.monospaced())
                        .padding(.horizontal,10).padding(.vertical,4).background(panel,in:RoundedRectangle(cornerRadius:6))
                }
            }
            Text("仅注册上述组合键，无需辅助功能或输入监控权限。隐私库中仅可恢复主窗口。")
                .font(.caption).foregroundColor(.secondary)
            if !desktop.feedback.isEmpty { Text(desktop.feedback).foregroundColor(.orange) }
        }
    }
}

private enum AirPlay {
    // libmpv's coreaudio driver identifies devices by their Core Audio UID.
    // Ask HAL for the transport so e.g. a HomePod named “客厅” is recognized.
    static func deviceUIDs() -> Set<String> {
        func address(_ selector:AudioObjectPropertySelector) -> AudioObjectPropertyAddress {
            AudioObjectPropertyAddress(mSelector:selector,mScope:kAudioObjectPropertyScopeGlobal,
                                       mElement:kAudioObjectPropertyElementMain)
        }
        let system = AudioObjectID(kAudioObjectSystemObject)
        var list = address(kAudioHardwarePropertyDevices)
        var bytes: UInt32 = 0
        guard AudioObjectGetPropertyDataSize(system,&list,0,nil,&bytes) == noErr,
              bytes > 0, bytes <= 65536, Int(bytes).isMultiple(of:MemoryLayout<AudioDeviceID>.size) else { return [] }
        var ids = [AudioDeviceID](repeating:0,count:Int(bytes)/MemoryLayout<AudioDeviceID>.size)
        let status = ids.withUnsafeMutableBytes { buffer in
            AudioObjectGetPropertyData(system,&list,0,nil,&bytes,buffer.baseAddress!)
        }
        guard status == noErr else { return [] }
        var result = Set<String>()
        for id in ids where id != 0 {
            var transport = address(kAudioDevicePropertyTransportType)
            var kind: UInt32 = 0
            var count = UInt32(MemoryLayout<UInt32>.size)
            guard AudioObjectGetPropertyData(id,&transport,0,nil,&count,&kind) == noErr,
                  kind == kAudioDeviceTransportTypeAirPlay else { continue }
            var key = address(kAudioDevicePropertyDeviceUID)
            var ref: Unmanaged<CFString>?
            count = UInt32(MemoryLayout.size(ofValue:ref))
            if AudioObjectGetPropertyData(id,&key,0,nil,&count,&ref) == noErr, let uid = ref?.takeRetainedValue() {
                result.insert("coreaudio/" + (uid as String))
            }
        }
        return result
    }
}

@MainActor
struct OutputSettings: View {
    @ObservedObject var player: Player
    @State private var wireless = Set<String>()
    var body: some View {
        VStack(alignment:.leading,spacing:10) {
            HStack {
                Label("音频输出与 AirPlay",systemImage:"airplayaudio").font(.headline)
                Spacer()
                Button("系统声音设置…") {
                    if let url = URL(string:"x-apple.systempreferences:com.apple.preference.sound") {
                        NSWorkspace.shared.open(url)
                    }
                }
            }
            if player.playing?.isPublic == true {
                HStack {
                    Picker("输出到",selection:Binding(get:{ player.outputDevice },set:{ player.route($0) })) {
                        Text("跟随系统").tag("")
                        ForEach(player.devices.indices,id:\.self) { i in
                            let device = player.devices[i]
                            let id = device.string("id")
                            let name = device.string("name").isEmpty ? id : device.string("name")
                            Text((wireless.contains(id) ? "AirPlay · " : "") + name).tag(id)
                        }
                        if !player.outputDevice.isEmpty && !player.devices.contains(where:{ $0.string("id") == player.outputDevice }) {
                            Text("设备未连接").tag(player.outputDevice)
                        }
                    }
                    Button("刷新") { refresh() }
                }
            }
            Text("播放普通视频或音乐时可选择已连接的输出设备。未看到音箱时，在 macOS 控制中心的「声音」中连接 AirPlay，再选择「跟随系统」。仅传输声音。")
                .font(.caption).foregroundColor(.secondary).fixedSize(horizontal:false,vertical:true)
        }.onAppear { refresh() }
            .onChange(of:player.playing?.id) { _ in refresh() }
            .onReceive(NotificationCenter.default.publisher(for:NSApplication.didBecomeActiveNotification)) { _ in refresh() }
    }

    private func refresh() {
        player.refreshDevices()
        DispatchQueue.global(qos:.utility).async {
            let ids = AirPlay.deviceUIDs()
            DispatchQueue.main.async { wireless = ids }
        }
    }
}
