import AppKit
import CoreImage
import Network
import Security

// Wire-compatible Apple TLS-PSK. The pairing key exists only while the window is open.
func parameters(_ key: Data) -> NWParameters {
  let tls = NWProtocolTLS.Options()
  let options = tls.securityProtocolOptions
  sec_protocol_options_set_min_tls_protocol_version(options, .TLSv12)
  sec_protocol_options_set_max_tls_protocol_version(options, .TLSv12)
  sec_protocol_options_append_tls_ciphersuite(options, tls_ciphersuite_t(rawValue: 0x00A8)!)
  key.withUnsafeBytes { bytes in
    Data("penelope-voice-local-v2".utf8).withUnsafeBytes { identity in
      sec_protocol_options_add_pre_shared_key(options,
        DispatchData(bytes: bytes) as __DispatchData,
        DispatchData(bytes: identity) as __DispatchData)
    }
  }
  let params = NWParameters(tls: tls, tcp: NWProtocolTCP.Options())
  params.requiredInterfaceType = .wifi
  return params
}

final class Exchange {
  let remote: NWConnection
  let local: NWConnection
  var response = Data()
  var finish: (() -> Void)?
  init(_ connection: NWConnection, _ socket: String) {
    remote = connection
    local = NWConnection(to: .unix(path: socket), using: .tcp)
  }
  func close() {
    remote.cancel()
    local.cancel()
    finish?()
    finish = nil
  }
  func start() {
    remote.stateUpdateHandler = { [weak self] state in
      guard let self else { return }
      switch state {
      case .ready:
        guard let meta = self.remote.metadata(definition: NWProtocolTLS.definition) as? NWProtocolTLS.Metadata,
              sec_protocol_metadata_get_negotiated_tls_ciphersuite(meta.securityProtocolMetadata).rawValue == 0x00A8
        else { self.close(); return }
        self.read(4) { header in
          let count = header.reduce(0) { $0 * 256 + Int($1) }
          guard (2...98304).contains(count) else { self.close(); return }
          self.read(count) { packet in
            guard packet.first == 1, !packet.contains(10) else { self.close(); return }
            self.local.start(queue: .main)
            self.local.send(content: packet + Data([10]), completion: .contentProcessed { [weak self = self] err in
              if err != nil { self?.close() } else { self?.receive() }
            })
          }
        }
      case .failed, .cancelled: self.close()
      default: break
      }
    }
    remote.start(queue: .main)
    DispatchQueue.main.asyncAfter(deadline: .now() + 16) { [weak self] in self?.close() }
  }
  func read(_ length: Int, then: @escaping (Data) -> Void) {
    remote.receive(minimumIncompleteLength: length, maximumLength: length) { [weak self] bytes, _, _, err in
      guard let bytes, bytes.count == length, err == nil else { self?.close(); return }
      then(bytes)
    }
  }
  func receive() {
    local.receive(minimumIncompleteLength: 1, maximumLength: 65536) { [weak self] chunk, _, end, err in
      guard let self else { return }
      if let chunk { self.response.append(chunk) }
      guard err == nil, self.response.count <= 8388608 else { self.close(); return }
      if !end { self.receive(); return }
      var size = UInt32(self.response.count).bigEndian
      let packet = withUnsafeBytes(of: &size) { Data($0) } + self.response
      self.remote.send(content: packet, completion: .contentProcessed { [weak self] _ in self?.close() })
    }
  }
}

func privateHost(_ address: String) -> Bool {
  guard IPv4Address(address) != nil else { return false }
  let parts = address.split(separator: ".").compactMap { Int($0) }
  guard parts.count == 4 else { return false }
  return parts[0] == 10 || (parts[0] == 192 && parts[1] == 168)
    || (parts[0] == 172 && (16...31).contains(parts[1]))
}
if CommandLine.arguments.dropFirst().first == "--check" {
  precondition(privateHost("192.168.10.1") && privateHost("172.31.0.2"))
  precondition(!privateHost("127.0.0.1") && !privateHost("172.32.0.2") && !privateHost("8.8.8.8"))
  exit(0)
}
let socket = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".penelope-v2-local.surface").path
func ready() -> Bool {
  guard let attrs = try? FileManager.default.attributesOfItem(atPath: socket) else { return false }
  return attrs[.type] as? FileAttributeType == .typeSocket && attrs[.ownerAccountID] as? UInt32 == getuid()
    && (attrs[.posixPermissions] as? Int ?? 511) & 0o077 == 0
}
guard ready() else { exit(1) }
let ip = Process()
let pipe = Pipe()
ip.executableURL = URL(fileURLWithPath: "/usr/sbin/ipconfig")
ip.arguments = ["getifaddr", "en0"]
ip.standardOutput = pipe
try ip.run()
let host = String(decoding: pipe.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
  .trimmingCharacters(in: .whitespacesAndNewlines)
guard privateHost(host) else { exit(1) }
var key = Data(count: 32)
guard key.withUnsafeMutableBytes({ SecRandomCopyBytes(kSecRandomDefault, 32, $0.baseAddress!) }) == errSecSuccess else { exit(1) }
let config = parameters(key)
config.requiredLocalEndpoint = .hostPort(host: NWEndpoint.Host(host), port: 48728)
let listener = try NWListener(using: config)
var sessions = [ObjectIdentifier: Exchange]()
listener.newConnectionHandler = { connection in
  guard sessions.count < 6, ready() else { connection.cancel(); return }
  let id = ObjectIdentifier(connection)
  let session = Exchange(connection, socket)
  sessions[id] = session
  session.finish = { sessions.removeValue(forKey: id) }
  session.start()
}
listener.stateUpdateHandler = { state in if case .failed = state { exit(1) } }
listener.start(queue: .main)
let timer = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { _ in
  if !ready() { NSApp.terminate(nil) }
}
let code = Data("penelope-wifi-v2|\(host)|\(key.base64EncodedString())".utf8)
let filter = CIFilter(name: "CIQRCodeGenerator")!
filter.setValue(code, forKey: "inputMessage")
let image = filter.outputImage!.transformed(by: .init(scaleX: 7, y: 7))
let rep = NSCIImageRep(ciImage: image)
let qr = NSImage(size: rep.size)
qr.addRepresentation(rep)
let app = NSApplication.shared
app.setActivationPolicy(.regular)
let side = qr.size.width + 56
let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: side, height: side),
  styleMask: [.titled, .closable], backing: .buffered, defer: false)
window.title = "Pénélope V2 · fermer pour couper le Wi-Fi"
window.backgroundColor = .white
window.sharingType = .none
window.isReleasedWhenClosed = false
let view = NSImageView(frame: NSRect(x: 28, y: 28, width: qr.size.width, height: qr.size.height))
view.image = qr
window.contentView?.addSubview(view)
NotificationCenter.default.addObserver(forName: NSWindow.willCloseNotification, object: window, queue: .main) { _ in
  NSApp.terminate(nil)
}
window.center()
window.makeKeyAndOrderFront(nil)
app.activate(ignoringOtherApps: true)
app.run()
