// Read-only AppleSMC probe. Emit the OS thermal signal even on machines
// that do not expose SMC keys. Never write a key or change fan control.
import Foundation
import IOKit

func fourCC(_ name: String) -> UInt32 {
    name.utf8.reduce(UInt32(0)) { ($0 << 8) | UInt32($1) }
}

struct SMC {
    let connection: io_connect_t

    // AppleSMC uses a fixed 80-byte SMCParamStruct on 64-bit Macs.
    func call(_ key: String, command: UInt8, size: UInt32 = 0) -> Data? {
        var input = Data(count: 80)
        var output = Data(count: 80)
        var length = 80
        input.withUnsafeMutableBytes { raw in
            raw.storeBytes(of: fourCC(key), toByteOffset: 0, as: UInt32.self)
            raw.storeBytes(of: size, toByteOffset: 28, as: UInt32.self)
            raw[42] = command
        }
        let result = input.withUnsafeBytes { src in
            output.withUnsafeMutableBytes { dst in
                IOConnectCallStructMethod(connection, 2, src.baseAddress, src.count,
                                          dst.baseAddress, &length)
            }
        }
        guard result == KERN_SUCCESS, length == 80, output[40] == 0 else { return nil }
        return output
    }

    func value(_ key: String) -> Double? {
        guard let info = call(key, command: 9) else { return nil }
        let size = info.withUnsafeBytes { $0.loadUnaligned(fromByteOffset: 28, as: UInt32.self) }
        let kind = info.withUnsafeBytes { $0.loadUnaligned(fromByteOffset: 32, as: UInt32.self) }
        guard size > 0, size <= 32, let data = call(key, command: 5, size: size) else { return nil }
        let pair = UInt16(data[48]) << 8 | UInt16(data[49])
        switch (kind, size) {
        case (fourCC("flt "), 4):
            return Double(data.withUnsafeBytes { $0.loadUnaligned(fromByteOffset: 48, as: Float.self) })
        case (fourCC("sp78"), 2): return Double(Int16(bitPattern: pair)) / 256
        case (fourCC("fpe2"), 2): return Double(pair) / 4
        case (fourCC("ui8 "), 1): return Double(data[48])
        default: return nil
        }
    }

    func sample() -> [String: Any] {
        var fields = [String: Any]()
        // Only known CPU/GPU die keys. Peak across responding sensors.
        for (label, keys) in [
            ("cpu_c", "Tp01 Tp05 Tp09 Tp0D Tp0H Tp0L Tp0P Tp0T Tp0X Tp0b Tp0f Tp0j Te05 Te09 Te0H Tp04 Tp0C TC0P TC0D"),
            ("gpu_c", "Tg05 Tg0D Tg0L Tg0T Tg0f Tg0j Tg0K Tg0d Tg0G Tg0H TG0P TG0D")
        ] {
            if let peak = keys.split(separator: " ").compactMap({ value(String($0)) })
                .filter({ $0.isFinite && $0 >= 10 && $0 < 130 }).max() {
                fields[label] = (peak * 10).rounded() / 10
            }
        }
        if let count = value("FNum"), (0...8).contains(count) {
            fields["fans_rpm"] = (0..<Int(count)).map { i -> Any in
                guard let rpm = value("F\(i)Ac"), (0...20000).contains(rpm) else { return NSNull() }
                return Int(rpm.rounded())
            }
        }
        return fields
    }
}

func readings() -> [String: Any] {
    let service = IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching("AppleSMC"))
    guard service != 0 else { return [:] }
    defer { IOObjectRelease(service) }
    var connection: io_connect_t = 0
    guard IOServiceOpen(service, mach_task_self_, 0, &connection) == KERN_SUCCESS else { return [:] }
    defer { IOServiceClose(connection) }
    return SMC(connection: connection).sample()
}

var fields = readings()
switch ProcessInfo.processInfo.thermalState {
case .nominal: fields["state"] = "nominal"
case .fair: fields["state"] = "fair"
case .serious: fields["state"] = "serious"
case .critical: fields["state"] = "critical"
@unknown default: break
}
FileHandle.standardOutput.write(try JSONSerialization.data(withJSONObject: fields, options: [.sortedKeys]))
