import AppKit
import CryptoKit
import LocalAuthentication
import Security
import SwiftUI

// LARightStore persists its key in the data protection keychain. Locally
// signed builds may not have a provisioned application identifier. On newer
// Macs keep the private operation in the Secure Enclave without a permanent
// keychain item. Only the public key is needed to enroll after password login.
@available(macOS 14.0,*)
private enum DeviceTouchID {
    typealias Key = SecureEnclave.P256.KeyAgreement.PrivateKey

    static func enroll(_ secret:Data, for binding:String) async throws -> VaultCredential {
        var error: Unmanaged<CFError>?
        guard let access = SecAccessControlCreateWithFlags(nil, kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
                                                           [.privateKeyUsage,.biometryCurrentSet], &error) else {
            if let error = error { throw error.takeRetainedValue() }
            throw CocoaError(.featureUnsupported)
        }
        let key = try Key(accessControl:access)
        try Task.checkCancellation()
        return try VaultCredential.seal(secret,for:binding,publicKey:key.publicKey,protectedKey:key.dataRepresentation)
    }

    // The key agreement itself requires the current fingerprint set. Run it
    // off the main actor and invalidate the prompt when the vault is locked.
    static func authorize(_ record:VaultCredential, for binding:String) async throws -> HPKE.Recipient {
        let context = LAContext()
        context.localizedReason = "解锁 DaoWave 隐私库"
        context.localizedFallbackTitle = ""
        defer { context.invalidate() }
        return try await withTaskCancellationHandler {
            try Task.checkCancellation()
            let key = try Key(dataRepresentation:record.protectedKey,authenticationContext:context)
            return try record.recipient(using:key,for:binding)
        } onCancel: {
            context.invalidate()
        }
    }
}

@MainActor
final class VaultBiometry: ObservableObject {
    private let identifier = "com.dao.bilingual-player.vault.touch-id.v1"
    private let preference = "DaoWave.biometry.binding"
    private let file: VaultCredentialFile
    private var request: Task<Void,Never>?
    private var registration: Task<Void,Never>?
    var authenticating: Bool { request != nil }
    @Published private(set) var binding = ""
    @Published private var saved: Saved?
    @Published private(set) var writing = false
    @Published var enroll = false

    private enum Saved {
        case device(VaultCredential)
        case keychain(String)
        case unreadable
    }

    init(directory:URL) { file = VaultCredentialFile(directory:directory) }

    var hasCredential: Bool { saved != nil }
    var matches: Bool {
        switch saved {
        case .device(let record):
            if #available(macOS 14.0,*) { return record.binding == binding && SecureEnclave.isAvailable }
            return false
        case .keychain(let id): return id == binding
        default: return false
        }
    }
    @Published private(set) var available = false
    var canUnlock: Bool { available && matches && !writing && !authenticating }

    // Never query LocalAuthentication on each password keystroke or redraw.
    func refreshAvailability() {
        guard #available(macOS 13.0,*), !binding.isEmpty else { available = false; return }
        let context = LAContext()
        let ready = context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics,error:nil)
            && context.biometryType == .touchID
        if available != ready { available = ready }
    }

    private func reload() {
        do {
            if let record = try file.load() { saved = .device(record) }
            else if let id = UserDefaults.standard.string(forKey:preference), !id.isEmpty { saved = .keychain(id) }
            else { saved = nil }
        } catch { saved = .unreadable }
    }

    func prepare(_ id:String) {
        binding = id
        enroll = false
        if !id.isEmpty { reload() }
        refreshAvailability()
    }
    func cancel() {
        request?.cancel()
        request = nil
        registration?.cancel()
        prepare("")
    }

    // Never display or log an arbitrary system description or userInfo here.
    private func failure(_ error:Error, action:String) -> String {
        let cause = error as NSError
        let status = cause.userInfo[NSUnderlyingErrorKey] as? NSError ?? cause
        if status.domain == NSOSStatusErrorDomain && status.code == Int(errSecMissingEntitlement) {
            return "当前应用签名没有钥匙串权限（\(status.code)），请使用原密码解锁。"
        }
        if cause.domain == NSCocoaErrorDomain || status.domain == NSPOSIXErrorDomain {
            return "Touch ID \(action)失败（\(status.code)），请检查本机凭据目录的访问权限和剩余空间。"
        }
        if let la = error as? LAError {
            switch la.code {
            case .userCancel, .systemCancel, .appCancel, .userFallback: return "已取消 Touch ID 验证。"
            case .biometryLockout: return "Touch ID 已锁定，请先用 Mac 登录密码解锁系统。"
            default: break
            }
        }
        return "Touch ID \(action)失败（\(status.code)），请使用原密码解锁。"
    }

    func save(_ secret:String, for id:String, player:Player) {
        guard #available(macOS 13.0,*), available, binding == id, !writing, !hasCredential else { return }
        writing = true
        registration = Task {
            var bytes = Data(secret.utf8)
            defer { bytes.resetBytes(in:0..<bytes.count); writing = false; registration = nil }
            do {
                try Task.checkCancellation()
                if #available(macOS 14.0,*), SecureEnclave.isAvailable {
                    let record = try await DeviceTouchID.enroll(bytes,for:id)
                    try Task.checkCancellation()
                    guard binding == id, player.unlocked, NSApp.isActive else { return }
                    try file.save(record)
                    saved = .device(record)
                } else {
                    let right = LARight(requirement:.biometryCurrentSet)
                    let stored = try await LARightStore.shared.saveRight(right,identifier:identifier,secret:bytes)
                    UserDefaults.standard.set(id,forKey:preference)
                    saved = .keychain(id)
                    await stored.deauthorize()
                }
                if !Task.isCancelled && player.section == .vault {
                    player.message = "已开启本机 Touch ID 解锁，请继续保管原密码。"
                }
            } catch {
                if !Task.isCancelled && player.section == .vault { player.message = failure(error,action:"保存凭据") }
            }
        }
    }

    func remove(player:Player) {
        guard #available(macOS 13.0,*), !writing, !authenticating, let current = saved else { return }
        writing = true
        Task {
            defer { writing = false }
            do {
                switch current {
                case .keychain:
                    do { try await LARightStore.shared.removeRight(forIdentifier:identifier) }
                    catch let error as NSError where error.domain == NSOSStatusErrorDomain && error.code == Int(errSecItemNotFound) {}
                    UserDefaults.standard.removeObject(forKey:preference)
                case .device, .unreadable:
                    try file.remove()
                }
                reload()
                if player.section == .vault { player.message = "本机 Touch ID 凭据已移除。" }
            } catch {
                if player.section == .vault { player.message = failure(error,action:"移除凭据") }
            }
        }
    }

    private func foreground() async throws {
        // A system sheet can briefly resign the app. Never submit the
        // password if the window was hidden, the user switched or we locked.
        for _ in 0..<10 where !NSApp.isActive { try await Task.sleep(nanoseconds:50_000_000) }
        try Task.checkCancellation()
        guard NSApp.isActive else { throw CancellationError() }
    }

    @available(macOS 13.0,*)
    private func legacySecret() async throws -> Data {
        let right = try await LARightStore.shared.right(forIdentifier:identifier)
        defer { right.deauthorize(completion:{}) }
        try Task.checkCancellation()
        try await right.authorize(localizedReason:"使用 Touch ID 解锁 DaoWave 隐私库")
        try await foreground()
        return try await right.secret.rawData
    }

    func read(completion:@escaping (String?,String?) -> Void) {
        guard #available(macOS 13.0,*), canUnlock, let current = saved else {
            completion(nil,nil)
            return
        }
        let id = binding
        request = Task {
            defer { if !Task.isCancelled { request = nil } }
            do {
                var data: Data
                switch current {
                case .device(let record):
                    guard #available(macOS 14.0,*) else { throw CocoaError(.featureUnsupported) }
                    var recipient = try await DeviceTouchID.authorize(record,for:id)
                    try await foreground()
                    data = try recipient.open(record.ciphertext)
                case .keychain: data = try await legacySecret()
                case .unreadable: throw CocoaError(.fileReadCorruptFile)
                }
                defer { data.resetBytes(in:0..<data.count) }
                try Task.checkCancellation()
                guard NSApp.isActive, binding == id else { completion(nil,nil); return }
                completion(String(data:data,encoding:.utf8),nil)
            } catch {
                if !Task.isCancelled {
                    refreshAvailability()
                    completion(nil,failure(error,action:"验证"))
                }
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
            } else if access.hasCredential {
                if access.matches && access.available {
                    Button { player.touchUnlock() } label: {
                        Label("使用 Touch ID 解锁",systemImage:"touchid")
                    }
                } else {
                    Text("本机凭据或 Touch ID 不可用，请使用密码。更换指纹或隐私库后可移除凭据并重新启用。").font(.caption)
                }
                Button("移除本机 Touch ID 凭据") { access.remove(player:player) }
                    .buttonStyle(.link)
            } else if access.available {
                Toggle("用密码解锁后启用 Touch ID",isOn:$access.enroll)
                if access.enroll {
                    Text("解锁凭据仅保存在本机，由当前指纹保护。此 Mac 已登记的任何指纹都能解锁。")
                        .font(.caption).foregroundColor(.secondary).fixedSize(horizontal:false,vertical:true)
                }
            }
        }.disabled(player.busy)
    }
}
