import AppKit
import CoreImage

// Clé éphémère en mémoire uniquement, sans presse-papiers ni fichier.
let code = FileHandle.standardInput.readDataToEndOfFile()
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
