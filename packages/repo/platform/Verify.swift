// Thin C entry points for the OS primitives. Manifest policy belongs to Beak.
import CryptoKit
import Foundation

@c(beak_verify)
public func verify(_ key: UnsafeRawPointer, _ signature: UnsafeRawPointer,
                   _ message: UnsafeRawPointer?, _ length: Int) -> Int32 {
    guard let publicKey = try? Curve25519.Signing.PublicKey(
        rawRepresentation: UnsafeRawBufferPointer(start: key, count: 32)
    ) else { return 0 }
    let bytes = UnsafeRawBufferPointer(start: message, count: length)
    let signed = UnsafeRawBufferPointer(start: signature, count: 64)
    return publicKey.isValidSignature(signed, for: bytes) ? 1 : 0
}

private final class Digest {
    var hash = SHA256()
}

@c(beak_sha_new)
public func newDigest() -> UnsafeMutableRawPointer {
    Unmanaged.passRetained(Digest()).toOpaque()
}

@c(beak_sha_update)
public func update(_ digest: UnsafeMutableRawPointer, _ bytes: UnsafeRawPointer?, _ length: Int) {
    let owner = Unmanaged<Digest>.fromOpaque(digest).takeUnretainedValue()
    owner.hash.update(bufferPointer: UnsafeRawBufferPointer(start: bytes, count: length))
}

@c(beak_sha_read)
public func readDigest(_ digest: UnsafeMutableRawPointer, _ out: UnsafeMutableRawPointer) {
    let owner = Unmanaged<Digest>.fromOpaque(digest).takeUnretainedValue()
    owner.hash.finalize().withUnsafeBytes { bytes in
        out.copyMemory(from: bytes.baseAddress!, byteCount: bytes.count)
    }
}

@c(beak_sha_drop)
public func dropDigest(_ digest: UnsafeMutableRawPointer) {
    Unmanaged<Digest>.fromOpaque(digest).release()
}
