import Foundation
#if canImport(CryptoKit)
import CryptoKit
#endif

// A device-bound Secure Enclave key representation and an HPKE message.
// Neither a password nor an exportable private key belongs in this file.
struct VaultCredential: Codable {
    let binding: String
    let protectedKey: Data
    let encapsulatedKey: Data
    let ciphertext: Data

    func validate() throws {
        // SHA-256 header ID, uncompressed P-256 point and a 16-byte GCM
        // tag appended to a vault password (10 characters to 512 bytes).
        guard binding.utf8.count == 64, binding.allSatisfy({ $0.isASCII && $0.isHexDigit }),
              (1...32*1024).contains(protectedKey.count), encapsulatedKey.count == 65,
              (10...512).contains(ciphertext.count - 16) else { throw CocoaError(.fileReadCorruptFile) }
    }
}

#if canImport(CryptoKit)
@available(macOS 14.0,*)
extension VaultCredential {
    // Keep the header digest in the authenticated key schedule, even if
    // somebody replaces the cleartext binding in the local metadata.
    private static func info(_ binding:String) -> Data {
        Data("com.dao.bilingual-player.vault.touch-id.v2/\(binding)".utf8)
    }

    static func seal(_ secret:Data, for binding:String, publicKey:P256.KeyAgreement.PublicKey,
                     protectedKey:Data) throws -> Self {
        var sender = try HPKE.Sender(recipientKey:publicKey, ciphersuite:.P256_SHA256_AES_GCM_256,
                                     info:info(binding))
        return Self(binding:binding, protectedKey:protectedKey, encapsulatedKey:sender.encapsulatedKey,
                    ciphertext:try sender.seal(secret))
    }

    func recipient<Key:HPKEDiffieHellmanPrivateKey>(using key:Key, for id:String) throws -> HPKE.Recipient {
        guard binding == id else { throw CocoaError(.fileReadCorruptFile) }
        return try HPKE.Recipient(privateKey:key, ciphersuite:.P256_SHA256_AES_GCM_256,
                                  info:Self.info(id), encapsulatedKey:encapsulatedKey)
    }
}
#endif

// Keep the device credential out of portable vaults, settings and backups.
struct VaultCredentialFile {
    private let folder: URL
    var url: URL { folder.appendingPathComponent("touch-id-v2.json") }

    init(directory:URL) {
        folder = directory.appendingPathComponent("DeviceCredentials",isDirectory:true)
    }

    private func checkFolder() throws {
        let attributes = try FileManager.default.attributesOfItem(atPath:folder.path)
        guard attributes[.type] as? FileAttributeType == .typeDirectory else {
            throw CocoaError(.fileWriteNoPermission)
        }
    }

    func load() throws -> VaultCredential? {
        let attributes: [FileAttributeKey:Any]
        do {
            try checkFolder()
            attributes = try FileManager.default.attributesOfItem(atPath:url.path)
        } catch CocoaError.fileNoSuchFile, CocoaError.fileReadNoSuchFile { return nil }
        guard attributes[.type] as? FileAttributeType == .typeRegular,
              let size = attributes[.size] as? NSNumber, size.intValue <= 64 * 1024 else {
            throw CocoaError(.fileReadCorruptFile)
        }
        let record = try JSONDecoder().decode(VaultCredential.self,from:Data(contentsOf:url))
        try record.validate()
        return record
    }

    func save(_ record:VaultCredential) throws {
        try record.validate()
        let fm = FileManager.default
        try fm.createDirectory(at:folder,withIntermediateDirectories:true,attributes:[.posixPermissions:0o700])
        try checkFolder()
        #if os(macOS)
        var directory = folder
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try directory.setResourceValues(values)
        #endif
        // Publish only a complete record, without overwriting another enrollment.
        let temporary = folder.appendingPathComponent(UUID().uuidString)
        try JSONEncoder().encode(record).write(to:temporary,options:.withoutOverwriting)
        defer { try? fm.removeItem(at:temporary) }
        try fm.setAttributes([.posixPermissions:0o600],ofItemAtPath:temporary.path)
        try fm.moveItem(at:temporary,to:url)
    }

    func remove() throws {
        // Never recursively delete a directory placed at the credential path.
        do { try checkFolder() }
        catch CocoaError.fileNoSuchFile, CocoaError.fileReadNoSuchFile { return }
        guard unlink(url.path) == 0 || errno == ENOENT else {
            throw POSIXError(POSIXErrorCode(rawValue:errno) ?? .EIO)
        }
    }
}
