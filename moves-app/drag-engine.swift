import AppKit

enum Mode: Sendable {
  case idle
  case move
  case resize
}

struct Bindings: Sendable {
  var move: CGEventFlags
  var resize: CGEventFlags
  var closestCorner: Bool

  func mode(for held: CGEventFlags) -> Mode {
    if held.isEmpty {
      return .idle
    }
    if held == move {
      return .move
    }
    if held == resize {
      return .resize
    }
    return .idle
  }
}

struct Session: Sendable {
  var id: UInt64 = 0
  var mode = Mode.idle
  var start = CGPoint.zero
  var mouse = CGPoint.zero
  var closestCorner = false
}

final class DragEngine: @unchecked Sendable {
  private let condition = NSCondition()
  private var bindings: Bindings
  private var session = Session()
  private var pending = false
  private var keyTap: CFMachPort?
  private var mouseTap: CFMachPort?
  private var shortcutInProgress = false
  private var since: CGEventTimestamp = 0

  init(bindings: Bindings) {
    self.bindings = bindings
  }

  func start() {
    spawn("taps") { self.runTaps() }
    spawn("windows") { self.runWindows() }
  }

  func update(_ bindings: Bindings) {
    condition.withLock { self.bindings = bindings }
  }

  fileprivate func handle(_ type: CGEventType, _ event: CGEvent) {
    if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
      CGEvent.tapEnable(tap: keyTap!, enable: true)
      if session.mode != .idle {
        CGEvent.tapEnable(tap: mouseTap!, enable: true)
      }
      return
    }
    if type == .mouseMoved && event.timestamp < since {
      return
    }
    let held = event.flags.intersection(modifierFlags)
    if type == .keyDown {
      shortcutInProgress = !held.subtracting(.maskSecondaryFn).isEmpty
    } else if held.isEmpty {
      shortcutInProgress = false
    }
    condition.lock()
    let mode = type == .keyDown || shortcutInProgress ? Mode.idle : bindings.mode(for: held)
    let changed = mode != session.mode
    if changed {
      let location = CGEvent(source: nil)?.location ?? event.location
      session = Session(
        id: session.id + 1, mode: mode, start: location, mouse: location,
        closestCorner: bindings.closestCorner)
    } else if type == .mouseMoved {
      session.mouse = event.location
    }
    if changed || mode != .idle {
      pending = true
      condition.signal()
    }
    condition.unlock()
    if changed {
      since = event.timestamp
      CGEvent.tapEnable(tap: mouseTap!, enable: mode != .idle)
    }
  }

  private func runTaps() {
    keyTap = makeTap([.flagsChanged, .keyDown])
    mouseTap = makeTap([.mouseMoved])
    CGEvent.tapEnable(tap: mouseTap!, enable: false)
    CFRunLoopRun()
  }

  private func makeTap(_ types: [CGEventType]) -> CFMachPort {
    let tap = CGEvent.tapCreate(
      tap: .cgSessionEventTap, place: .headInsertEventTap, options: .listenOnly,
      eventsOfInterest: types.reduce(0) { $0 | CGEventMask(1) << $1.rawValue },
      callback: { _, type, event, engine in
        Unmanaged<DragEngine>.fromOpaque(engine!).takeUnretainedValue().handle(type, event)
        return Unmanaged.passUnretained(event)
      },
      userInfo: Unmanaged.passUnretained(self).toOpaque())!
    CFRunLoopAddSource(
      CFRunLoopGetCurrent(), CFMachPortCreateRunLoopSource(nil, tap, 0), .commonModes)
    return tap
  }

  private func runWindows() {
    var grab: Grab?
    var grabbed: UInt64 = 0
    while true {
      condition.lock()
      while !pending {
        condition.wait()
      }
      pending = false
      let session = self.session
      condition.unlock()
      if session.id != grabbed {
        grab?.release()
        grab = Grab(session)
        grabbed = session.id
      }
      grab?.follow(session.mouse)
    }
  }
}

private func spawn(_ name: String, _ body: @escaping @Sendable () -> Void) {
  let thread = Thread(block: body)
  thread.name = name
  thread.qualityOfService = .userInteractive
  thread.start()
}

private let modifierFlags: CGEventFlags = [
  .maskControl, .maskAlternate, .maskCommand, .maskShift, .maskSecondaryFn,
]
