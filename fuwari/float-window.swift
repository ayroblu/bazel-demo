import AppKit
import Carbon.HIToolbox
import Quartz
import UniformTypeIdentifiers

final class FloatWindow: NSPanel, NSWindowDelegate {
  private let image: CGImage
  private let originalSize: NSSize
  private let onClose: (FloatWindow) -> Void
  private let closeButton = NSButton()
  private let popUpLabel = NSTextField(labelWithString: "")
  private var popUpTask: Task<Void, Never>?
  private var opacity = 1.0
  private var scale = 1.0
  private var isZooming = false
  private var dragOffset = NSPoint.zero

  init(screenshot: Screenshot, onClose: @escaping (FloatWindow) -> Void) {
    image = screenshot.image
    originalSize = screenshot.frame.size
    self.onClose = onClose
    super.init(
      contentRect: screenshot.frame, styleMask: [.borderless, .nonactivatingPanel, .resizable],
      backing: .buffered, defer: false)
    level = .floating
    collectionBehavior = [.canJoinAllSpaces, .stationary, .fullScreenAuxiliary]
    hidesOnDeactivate = false
    isReleasedWhenClosed = false
    hasShadow = true
    minSize = NSSize(width: 30, height: 30)
    delegate = self

    let view = FloatView(frame: NSRect(origin: .zero, size: originalSize))
    view.wantsLayer = true
    view.layer?.contents = image
    view.menu = makeMenu()
    view.addTrackingArea(
      NSTrackingArea(
        rect: .zero, options: [.activeAlways, .mouseEnteredAndExited, .inVisibleRect],
        owner: self))
    contentView = view

    closeButton.attributedTitle = NSAttributedString(
      string: "×",
      attributes: [.foregroundColor: NSColor.white, .font: NSFont.boldSystemFont(ofSize: 14)])
    closeButton.isBordered = false
    closeButton.refusesFirstResponder = true
    closeButton.target = self
    closeButton.action = #selector(closeWindow)
    closeButton.frame = NSRect(x: 4, y: originalSize.height - 20, width: 16, height: 16)
    closeButton.autoresizingMask = [.maxXMargin, .minYMargin]
    closeButton.alphaValue = 0
    view.addSubview(closeButton)

    popUpLabel.frame = NSRect(x: 10, y: 10, width: 80, height: 26)
    popUpLabel.font = .boldSystemFont(ofSize: 20)
    popUpLabel.textColor = .white
    popUpLabel.alignment = .center
    popUpLabel.wantsLayer = true
    popUpLabel.layer?.backgroundColor = NSColor.black.withAlphaComponent(0.4).cgColor
    popUpLabel.layer?.cornerRadius = 10
    popUpLabel.alphaValue = 0
    view.addSubview(popUpLabel)
  }

  override var canBecomeKey: Bool { true }

  override func constrainFrameRect(_ frameRect: NSRect, to screen: NSScreen?) -> NSRect {
    frameRect
  }

  func show() {
    alphaValue = 0
    makeKeyAndOrderFront(nil)
    NSAnimationContext.runAnimationGroup { context in
      context.duration = fadeDuration
      animator().alphaValue = opacity
    }
  }

  func windowDidResize(_ notification: Notification) {
    if !isZooming {
      scale =
        frame.width > frame.height
        ? frame.height / originalSize.height : frame.width / originalSize.width
    }
    showPopUp("\(Int((scale * 100).rounded()))%")
  }

  override func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
    menuItem.action != #selector(resetZoom) || scale != 1
  }

  override func performKeyEquivalent(with event: NSEvent) -> Bool {
    guard event.modifierFlags.contains(.command) else {
      return super.performKeyEquivalent(with: event)
    }
    switch event.charactersIgnoringModifiers?.lowercased() {
    case "c": copyImage()
    case "s": saveImage()
    case "r": resetZoom()
    case "=", "+", "^": zoomIn()
    case "-": zoomOut()
    case "w": closeWindow()
    default: return super.performKeyEquivalent(with: event)
    }
    return true
  }

  override func keyDown(with event: NSEvent) {
    if Int(event.keyCode) == kVK_Escape {
      closeWindow()
    }
  }

  override func performClose(_ sender: Any?) {
    closeWindow()
  }

  override func mouseEntered(with event: NSEvent) {
    closeButton.animator().alphaValue = 0.5
  }

  override func mouseExited(with event: NSEvent) {
    closeButton.animator().alphaValue = 0
  }

  override func scrollWheel(with event: NSEvent) {
    opacity = min(max(opacity + event.deltaY * 0.005, 0.1), 1)
    alphaValue = opacity
  }

  override func mouseDown(with event: NSEvent) {
    let location = NSEvent.mouseLocation
    dragOffset = NSPoint(x: location.x - frame.minX, y: location.y - frame.minY)
  }

  override func mouseDragged(with event: NSEvent) {
    let location = NSEvent.mouseLocation
    alphaValue = min(opacity, UserDefaults.standard.double(forKey: DefaultsKey.movingOpacity))
    setFrameOrigin(NSPoint(x: location.x - dragOffset.x, y: location.y - dragOffset.y))
  }

  override func mouseUp(with event: NSEvent) {
    alphaValue = opacity
    if event.clickCount >= 2 {
      closeWindow()
    }
  }

  private func makeMenu() -> NSMenu {
    let menu = NSMenu()
    menu.addItem(
      withTitle: String(localized: "Copy to Clipboard"), action: #selector(copyImage),
      keyEquivalent: "c")
    menu.addItem(.separator())
    menu.addItem(
      withTitle: String(localized: "Save"), action: #selector(saveImage), keyEquivalent: "s")
    menu.addItem(.separator())
    menu.addItem(
      withTitle: String(localized: "Reset to Original Size"), action: #selector(resetZoom),
      keyEquivalent: "r")
    menu.addItem(
      withTitle: String(localized: "Zoom In"), action: #selector(zoomIn), keyEquivalent: "+")
    menu.addItem(
      withTitle: String(localized: "Zoom Out"), action: #selector(zoomOut), keyEquivalent: "-")
    menu.addItem(.separator())
    menu.addItem(
      withTitle: String(localized: "Close"), action: #selector(closeWindow), keyEquivalent: "w")
    return menu
  }

  @objc private func closeWindow() {
    Task {
      await NSAnimationContext.runAnimationGroup { context in
        context.duration = fadeDuration
        animator().alphaValue = 0
      }
      orderOut(nil)
      onClose(self)
    }
  }

  private func showPopUp(_ text: String) {
    popUpLabel.stringValue = text
    popUpLabel.animator().alphaValue = 1
    popUpTask?.cancel()
    popUpTask = Task {
      try? await Task.sleep(for: .seconds(1))
      if !Task.isCancelled {
        popUpLabel.animator().alphaValue = 0
      }
    }
  }

  @objc private func copyImage() {
    NSPasteboard.general.clearContents()
    NSPasteboard.general.writeObjects([NSImage(cgImage: image, size: originalSize)])
    showPopUp("Copy")
  }

  @objc private func saveImage() {
    let formatter = DateFormatter()
    formatter.dateFormat = "yyyy-MM-dd-HHmmss"
    let panel = NSSavePanel()
    panel.canCreateDirectories = true
    panel.showsTagField = false
    panel.nameFieldStringValue = "screenshot-\(formatter.string(from: Date()))"
    panel.level = .modalPanel
    let options = IKSaveOptions(imageProperties: [:], imageUTType: UTType.png.identifier)!
    options.addAccessoryView(to: panel)
    activateApp()
    guard panel.runModal() == .OK, let url = panel.url,
      let destination = CGImageDestinationCreateWithURL(
        url as CFURL, options.imageUTType as CFString, 1, nil)
    else { return }
    CGImageDestinationAddImage(destination, image, options.imageProperties as CFDictionary)
    CGImageDestinationFinalize(destination)
    showPopUp("Save")
  }

  @objc private func resetZoom() {
    zoom(to: 1)
  }

  @objc private func zoomIn() {
    zoom(to: scale + zoomStep)
  }

  @objc private func zoomOut() {
    zoom(to: scale - zoomStep)
  }

  private func zoom(to target: Double) {
    let rounded = (target * 100).rounded(.down) / 100
    if zoomRange.contains(rounded) {
      scale = rounded
    }
    let size = NSSize(width: originalSize.width * scale, height: originalSize.height * scale)
    let origin = NSPoint(x: frame.midX - size.width / 2, y: frame.midY - size.height / 2)
    isZooming = true
    setFrame(NSRect(origin: origin, size: size), display: true, animate: true)
    isZooming = false
    showPopUp("\(Int((scale * 100).rounded()))%")
  }
}

private final class FloatView: NSView {
  override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
}

private let fadeDuration = 0.2
private let zoomStep = 0.25
private let zoomRange = 0.25...2.5
