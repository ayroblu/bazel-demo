import AppKit
import os

struct Grab {
  private let session: Session
  private let app: AXUIElement
  private let window: AXUIElement
  private let name: String
  private let origin: CGPoint
  private let size: CGSize
  private let left: Bool
  private let top: Bool
  private let enhanced: Bool
  private let lookup: UInt64
  private var position: CGPoint
  private var extent: CGSize
  private var updates = 0
  private var total: UInt64 = 0
  private var worst: UInt64 = 0

  init?(_ session: Session) {
    let began = DispatchTime.now().uptimeNanoseconds
    guard session.mode != .idle, let found = windowUnder(session.start),
      let origin = found.window.read(kAXPositionAttribute, .cgPoint, CGPoint.zero),
      let size = found.window.read(kAXSizeAttribute, .cgSize, CGSize.zero)
    else { return nil }
    self.session = session
    app = found.app
    window = found.window
    name = NSRunningApplication(processIdentifier: found.pid)?.localizedName ?? "\(found.pid)"
    self.origin = origin
    self.size = size
    left = session.closestCorner && session.start.x < origin.x + size.width / 2
    top = session.closestCorner && session.start.y < origin.y + size.height / 2
    enhanced = app.value(enhancedUserInterface) as? Bool == true
    if enhanced {
      app.set(enhancedUserInterface, kCFBooleanFalse)
    }
    position = origin
    extent = size
    lookup = DispatchTime.now().uptimeNanoseconds - began
  }

  mutating func follow(_ mouse: CGPoint) {
    let began = DispatchTime.now().uptimeNanoseconds
    let dx = (mouse.x - session.start.x).rounded()
    let dy = (mouse.y - session.start.y).rounded()
    if session.mode == .move {
      guard place(CGPoint(x: origin.x + dx, y: origin.y + dy)) else { return }
    } else {
      let target = CGSize(
        width: max(minimumSide, size.width + (left ? -dx : dx)),
        height: max(minimumSide, size.height + (top ? -dy : dy)))
      guard target != extent else { return }
      extent = target
      window.write(kAXSizeAttribute, .cgSize, target)
      if left || top {
        let actual = window.read(kAXSizeAttribute, .cgSize, CGSize.zero) ?? target
        _ = place(
          CGPoint(
            x: left ? origin.x + size.width - actual.width : origin.x,
            y: top ? origin.y + size.height - actual.height : origin.y))
      }
    }
    let spent = DispatchTime.now().uptimeNanoseconds - began
    updates += 1
    total += spent
    worst = max(worst, spent)
  }

  func release() {
    if enhanced {
      app.set(enhancedUserInterface, kCFBooleanTrue)
    }
    let mode = session.mode == .move ? "move" : "resize"
    let mean = updates == 0 ? 0 : milliseconds(total / UInt64(updates))
    logger.log(
      """
      \(mode, privacy: .public) \(name, privacy: .public): lookup \
      \(milliseconds(lookup), format: .fixed(precision: 1)) ms, \(updates) updates, mean \
      \(mean, format: .fixed(precision: 1)) ms, worst \
      \(milliseconds(worst), format: .fixed(precision: 1)) ms
      """)
  }

  private mutating func place(_ target: CGPoint) -> Bool {
    guard target != position else { return false }
    position = target
    window.write(kAXPositionAttribute, .cgPoint, target)
    return true
  }
}

private func windowUnder(_ point: CGPoint) -> (pid: pid_t, app: AXUIElement, window: AXUIElement)? {
  let onScreen =
    CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
    as? [[String: Any]] ?? []
  for info in onScreen {
    guard info[kCGWindowLayer as String] as? Int == 0,
      info[kCGWindowAlpha as String] as? Double != 0,
      let bounds = info[kCGWindowBounds as String] as? NSDictionary,
      CGRect(dictionaryRepresentation: bounds)?.contains(point) == true,
      let pid = info[kCGWindowOwnerPID as String] as? pid_t,
      let number = info[kCGWindowNumber as String] as? CGWindowID
    else { continue }
    let app = AXUIElementCreateApplication(pid)
    AXUIElementSetMessagingTimeout(app, messagingTimeout)
    let windows = app.value(kAXWindowsAttribute) as? [AXUIElement] ?? []
    let window =
      windows.first { $0.windowNumber == number }
      ?? windows.first { $0.frame?.contains(point) == true }
    if let window {
      AXUIElementSetMessagingTimeout(window, messagingTimeout)
      return (pid, app, window)
    }
  }
  return nil
}

private let messagingTimeout: Float = 1

extension AXUIElement {
  fileprivate var windowNumber: CGWindowID? {
    perform {
      var number = CGWindowID(0)
      return _AXUIElementGetWindow(self, &number) == .success ? number : nil
    }
  }

  fileprivate var frame: CGRect? {
    guard let origin = read(kAXPositionAttribute, .cgPoint, CGPoint.zero),
      let size = read(kAXSizeAttribute, .cgSize, CGSize.zero)
    else { return nil }
    return CGRect(origin: origin, size: size)
  }

  fileprivate func read<T: BitwiseCopyable>(_ attribute: String, _ type: AXValueType, _ empty: T)
    -> T?
  {
    guard let value = value(attribute), CFGetTypeID(value) == AXValueGetTypeID() else { return nil }
    var result = empty
    return AXValueGetValue(value as! AXValue, type, &result) ? result : nil
  }

  fileprivate func value(_ attribute: String) -> CFTypeRef? {
    perform {
      var value: CFTypeRef?
      AXUIElementCopyAttributeValue(self, attribute as CFString, &value)
      return value
    }
  }

  fileprivate func set(_ attribute: String, _ value: CFTypeRef) {
    perform { _ = AXUIElementSetAttributeValue(self, attribute as CFString, value) }
  }

  fileprivate func write<T: BitwiseCopyable>(_ attribute: String, _ type: AXValueType, _ value: T) {
    var value = value
    set(attribute, AXValueCreate(type, &value)!)
  }

  private func perform<T>(_ call: () -> T) -> T {
    var owner = pid_t(0)
    AXUIElementGetPid(self, &owner)
    return owner == getpid() ? DispatchQueue.main.sync(execute: call) : call()
  }
}

@_silgen_name("_AXUIElementGetWindow")
private func _AXUIElementGetWindow(
  _ element: AXUIElement, _ number: UnsafeMutablePointer<CGWindowID>
) -> AXError

private let enhancedUserInterface = "AXEnhancedUserInterface"
private let minimumSide: CGFloat = 50

private func milliseconds(_ nanoseconds: UInt64) -> Double {
  Double(nanoseconds) / 1_000_000
}

private let logger = Logger(subsystem: "com.ayroblu.moves", category: "grab")
