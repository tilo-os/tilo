import CryptoKit
import Foundation
import ShellCore

public typealias ClosedKey = ShellCore.ClosedKey
public typealias ClosedKeyStore = ShellCore.ClosedKeyStore
public typealias MemoryClosedKeys = ShellCore.MemoryClosedKeys
public typealias KeychainClosedKeys = ShellCore.KeychainClosedKeys
public typealias ClosedProblem = ShellCore.ClosedProblem
public typealias ClosedBuild = ShellCore.ClosedBuild

extension ShellCore.ClosedKey {
    /// What the thing `id` is called in a push to this device, and so what the system keeps
    /// its notice under: `base64url(HMAC-SHA256(secret, "tilo told" 0 id)[0..<16])`, unpadded.
    /// A thing's own id says which workspace it came from, so it is in no push.
    public func name(of id: String) -> String {
        let said = Data("tilo told\0".utf8) + Data(id.utf8)
        let tag = Data(HMAC<SHA256>.authenticationCode(for: said, using: SymmetricKey(data: Data(kept.suffix(16)))))
        return tag.prefix(16).base64EncodedString()
            .replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: "=", with: "")
    }
}
