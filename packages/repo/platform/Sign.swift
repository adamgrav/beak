// The release tool alone needs these operations. It owns the seed buffer.
import CryptoKit
import Foundation

@c(beak_new_key)
public func newKey(_ out: UnsafeMutableRawPointer) {
    var raw = Curve25519.Signing.PrivateKey().rawRepresentation
    defer { raw.resetBytes(in: 0..<raw.count) }
    raw.copyBytes(to: out.assumingMemoryBound(to: UInt8.self), count: raw.count)
}

@c(beak_public_key)
public func publicKey(_ seed: UnsafeRawPointer, _ out: UnsafeMutableRawPointer) -> Int32 {
    guard let key = try? Curve25519.Signing.PrivateKey(
        rawRepresentation: UnsafeRawBufferPointer(start: seed, count: 32)
    ) else { return 0 }
    let data = key.publicKey.rawRepresentation
    data.copyBytes(to: out.assumingMemoryBound(to: UInt8.self), count: data.count)
    return 1
}

@c(beak_sign)
public func sign(_ seed: UnsafeRawPointer, _ message: UnsafeRawPointer?,
                 _ length: Int, _ out: UnsafeMutableRawPointer) -> Int32 {
    let data = UnsafeRawBufferPointer(start: message, count: length)
    guard let key = try? Curve25519.Signing.PrivateKey(
        rawRepresentation: UnsafeRawBufferPointer(start: seed, count: 32)
    ), let signature = try? key.signature(for: data) else { return 0 }
    signature.copyBytes(to: out.assumingMemoryBound(to: UInt8.self), count: signature.count)
    return 1
}
