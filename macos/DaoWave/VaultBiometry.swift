import AppKit
import LocalAuthentication
import SwiftUI

// The system stores the secret under a biometry-current-set right. Defaults
// contain only a digest of the wrapped vault header, never a recovery secret.
@MainActor
final class VaultBiometry: ObservableObject {
    private let identifier = "com.dao.bilingual-player.vault.touch-id.v1"
    private let preference = "DaoWave.biometry.binding"
    private var request: Task<Void,Never>?
    var authenticating: Bool { request != nil }
    @Published private(set) var binding = ""
    @Published private(set) var saved = UserDefaults.standard.string(forKey:"DaoWave.biometry.binding") ?? ""
    @Published private(set) var writing = false
    @Published var enroll = false
    var available: Bool {
        guard #available(macOS 13.0,*), !binding.isEmpty else { return false }
        let context = LAContext()
        return context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics,error:nil)
            && context.biometryType == .touchID
    }

    func prepare(_ id:String) {
        binding = id
        enroll = false
    }
    func cancel() {
        request?.cancel()
        request = nil
        prepare("")
    }

    func save(_ secret:String, for id:String, player:Player) {
        guard #available(macOS 13.0,*), available, binding == id, !writing, saved.isEmpty else { return }
        writing = true
        Task {
            var bytes = Data(secret.utf8)
            defer { bytes.resetBytes(in:0..<bytes.count); writing = false }
            do {
                let right = LARight(requirement:.biometryCurrentSet)
                let stored = try await LARightStore.shared.saveRight(right,identifier:identifier,secret:bytes)
                await stored.deauthorize()
                UserDefaults.standard.set(id,forKey:preference)
                saved = id
                if player.section == .vault { player.message = "已开启本机 Touch ID 解锁，请继续保管原密码。" }
            } catch {
                if player.section == .vault { player.message = "系统未能保存 Touch ID 凭据，请继续使用密码解锁。" }
            }
        }
    }

    func remove(player:Player) {
        guard #available(macOS 13.0,*), !writing, !saved.isEmpty else { return }
        writing = true
        Task {
            defer { writing = false }
            do {
                try await LARightStore.shared.removeRight(forIdentifier:identifier)
                UserDefaults.standard.removeObject(forKey:preference)
                saved = ""
                player.message = "本机 Touch ID 凭据已移除。"
            } catch {
                player.message = "无法确认系统已移除凭据，请检查钥匙串并重试。"
            }
        }
    }

    func read(completion:@escaping (String?) -> Void) {
        guard #available(macOS 13.0,*), available, saved == binding, !writing else { completion(nil); return }
        request?.cancel()
        request = Task {
            defer { if !Task.isCancelled { request = nil } }
            do {
                let right = try await LARightStore.shared.right(forIdentifier:identifier)
                defer { right.deauthorize(completion:{}) }
                try Task.checkCancellation()
                try await right.authorize(localizedReason:"使用 Touch ID 解锁 DaoWave 隐私库")
                // The system prompt can briefly resign the app. Do not
                // retrieve the secret until foreground ownership returns.
                for _ in 0..<10 where !NSApp.isActive {
                    try await Task.sleep(nanoseconds:50_000_000)
                }
                try Task.checkCancellation()
                guard NSApp.isActive else { completion(nil); return }
                var data = try await right.secret.rawData
                defer { data.resetBytes(in:0..<data.count) }
                try Task.checkCancellation()
                completion(String(data:data,encoding:.utf8))
            } catch {
                if !Task.isCancelled { completion(nil) }
            }
        }
    }
}

@MainActor
struct BiometryControls: View {
    @ObservedObject var player: Player
    @ObservedObject var access: VaultBiometry
    var body: some View {
        VStack(alignment:.leading,spacing:9) {
            if access.writing {
                ProgressView("正在更新本机凭据…").controlSize(.small)
            } else if !access.saved.isEmpty {
                if access.binding == access.saved && access.available {
                    Button { player.touchUnlock() } label: {
                        Label("使用 Touch ID 解锁",systemImage:"touchid")
                    }
                } else {
                    Text("本机凭据或 Touch ID 不可用，请使用密码。").font(.caption)
                }
                Button("移除本机 Touch ID 凭据") { access.remove(player:player) }
                    .buttonStyle(.link)
            } else if access.available {
                Toggle("用密码解锁后启用 Touch ID",isOn:$access.enroll)
                if access.enroll {
                    Text("将密码保存在本机受当前指纹保护的系统钥匙串中。此 Mac 已登记的任何指纹都能解锁。")
                        .font(.caption).foregroundColor(.secondary).fixedSize(horizontal:false,vertical:true)
                }
            }
        }.disabled(player.busy)
    }
}
