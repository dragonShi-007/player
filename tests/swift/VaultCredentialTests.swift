import Foundation
#if canImport(CryptoKit)
import CryptoKit
#endif

enum VaultCredentialTests {
    private static func mustFail<T>(_ operation:() throws -> T) {
        do { _ = try operation(); preconditionFailure("Unexpectedly accepted invalid Touch ID state") }
        catch {}
    }

    static func run(in directory:URL) throws {
        let file = VaultCredentialFile(directory:directory)
        let id = String(repeating:"a",count:64)
        let record = VaultCredential(binding:id,protectedKey:Data([1]),encapsulatedKey:Data(repeating:2,count:65),
                                     ciphertext:Data(repeating:3,count:32))
        let missing = try file.load()
        precondition(missing == nil)
        try file.save(record)
        let reloaded = try VaultCredentialFile(directory:directory).load()
        precondition(reloaded?.binding == id && reloaded?.ciphertext == record.ciphertext)
        let attrs = try FileManager.default.attributesOfItem(atPath:file.url.path)
        precondition((attrs[.posixPermissions] as? NSNumber)?.intValue == 0o600)
        mustFail { try file.save(record) }
        try Data("broken".utf8).write(to:file.url)
        mustFail { try file.load() }
        try file.remove()
        try file.remove()
        let removed = try file.load()
        precondition(removed == nil)
        let other = directory.appendingPathComponent("unrelated")
        try Data([4]).write(to:other)
        try FileManager.default.createSymbolicLink(at:file.url,withDestinationURL:other)
        mustFail { try file.load() }
        try file.remove()
        precondition(FileManager.default.fileExists(atPath:other.path))

        // A redirected credential directory must not be read or modified.
        let alternate = directory.appendingPathComponent("alternate",isDirectory:true)
        let redirected = VaultCredentialFile(directory:alternate)
        let fm = FileManager.default
        try fm.createDirectory(at:alternate,withIntermediateDirectories:true)
        try fm.createSymbolicLink(at:redirected.url.deletingLastPathComponent(),
                                  withDestinationURL:file.url.deletingLastPathComponent())
        mustFail { try redirected.save(record) }
        try file.save(record)
        mustFail { try redirected.load() }
        mustFail { try redirected.remove() }
        precondition(fm.fileExists(atPath:file.url.path))
        try file.remove()
        #if canImport(CryptoKit)
        if #available(macOS 14.0,*) { try roundTrip(file, id:id) }
        #endif
    }

    #if canImport(CryptoKit)
    // Exercise the actual HPKE format without enrolling a CI machine or
    // prompting for a fingerprint. Production uses only a Secure Enclave key.
    @available(macOS 14.0,*)
    private static func roundTrip(_ file:VaultCredentialFile, id:String) throws {
        func open(_ value:VaultCredential, using key:P256.KeyAgreement.PrivateKey, for id:String) throws -> Data {
            var recipient = try value.recipient(using:key,for:id)
            return try recipient.open(value.ciphertext)
        }
        let key = P256.KeyAgreement.PrivateKey()
        let secret = Data("仅用于验证的本地密码-测试".utf8)
        let sealed = try VaultCredential.seal(secret,for:id,publicKey:key.publicKey,protectedKey:Data([5]))
        try file.save(sealed)
        let bytes = try Data(contentsOf:file.url)
        precondition(bytes.range(of:secret) == nil && bytes.range(of:Data(secret.base64EncodedString().utf8)) == nil)
        guard let record = try file.load() else { preconditionFailure("Missing Touch ID credential") }
        let recovered = try open(record,using:key,for:id)
        precondition(recovered == secret)
        mustFail { try open(record,using:P256.KeyAgreement.PrivateKey(),for:id) }
        let different = String(repeating:"b",count:64)
        mustFail { try open(record,using:key,for:different) }
        let replaced = VaultCredential(binding:different,protectedKey:record.protectedKey,
                                       encapsulatedKey:record.encapsulatedKey,ciphertext:record.ciphertext)
        mustFail { try open(replaced,using:key,for:different) }
        var changed = record.ciphertext
        changed[0] ^= 1
        let damaged = VaultCredential(binding:id,protectedKey:record.protectedKey,
                                      encapsulatedKey:record.encapsulatedKey,ciphertext:changed)
        mustFail { try open(damaged,using:key,for:id) }
        try file.remove()
    }
    #endif
}
