import AppKit
import Carbon.HIToolbox
import Observation
import ServiceManagement
import hotkey

nonisolated enum DefaultsKey {
  static let movingOpacity = "movingOpacity"
  static let suppressLoginItemAlert = "suppressAlertForLoginItem"
  static let captureShortcut = "captureShortcut"
}

@Observable
final class Preferences {
  var shortcut: Shortcut? {
    didSet {
      let encoded = shortcut.flatMap { try? JSONEncoder().encode($0) }
      UserDefaults.standard.set(encoded ?? Data(), forKey: DefaultsKey.captureShortcut)
      onShortcutChange()
    }
  }
  var launchAtLogin = SMAppService.mainApp.status == .enabled {
    didSet {
      if launchAtLogin {
        try? SMAppService.mainApp.register()
      } else {
        try? SMAppService.mainApp.unregister()
      }
    }
  }
  private(set) var isRecording = false {
    didSet { onShortcutChange() }
  }
  @ObservationIgnored var onShortcutChange: () -> Void = {}
  @ObservationIgnored private var monitor: Any?

  init() {
    UserDefaults.standard.register(defaults: [DefaultsKey.movingOpacity: 1.0])
    let stored = UserDefaults.standard.data(forKey: DefaultsKey.captureShortcut)
    shortcut = stored.map { try? JSONDecoder().decode(Shortcut.self, from: $0) } ?? defaultShortcut
  }

  func startRecording() {
    isRecording = true
    monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
      self?.record(event)
      return nil
    }
  }

  func stopRecording() {
    guard let monitor else { return }
    NSEvent.removeMonitor(monitor)
    self.monitor = nil
    isRecording = false
  }

  private func record(_ event: NSEvent) {
    if Int(event.keyCode) == kVK_Escape {
      stopRecording()
    } else if let recorded = Shortcut(event: event) {
      shortcut = recorded
      stopRecording()
    }
  }
}

private let defaultShortcut = Shortcut(
  keyCode: UInt32(kVK_ANSI_7), modifiers: NSEvent.ModifierFlags([.command, .shift]).rawValue,
  key: "7")
