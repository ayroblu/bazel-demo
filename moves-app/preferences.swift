import AppKit
import Observation
import ServiceManagement

enum Modifier: String, CaseIterable, Identifiable {
  case control
  case option
  case shift
  case command
  case fn

  var id: Self { self }

  var symbol: String {
    switch self {
    case .control: "⌃"
    case .option: "⌥"
    case .shift: "⇧"
    case .command: "⌘"
    case .fn: "fn"
    }
  }

  var flag: CGEventFlags {
    switch self {
    case .control: .maskControl
    case .option: .maskAlternate
    case .shift: .maskShift
    case .command: .maskCommand
    case .fn: .maskSecondaryFn
    }
  }
}

@MainActor
@Observable
final class Preferences {
  var move: Set<Modifier> {
    didSet { save(move, DefaultsKey.move) }
  }
  var resize: Set<Modifier> {
    didSet { save(resize, DefaultsKey.resize) }
  }
  var closestCorner: Bool {
    didSet {
      UserDefaults.standard.set(closestCorner, forKey: DefaultsKey.closestCorner)
      onChange(bindings)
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
  @ObservationIgnored var onChange: (Bindings) -> Void = { _ in }

  var bindings: Bindings {
    Bindings(move: flags(move), resize: flags(resize), closestCorner: closestCorner)
  }

  init() {
    UserDefaults.standard.register(defaults: [
      DefaultsKey.move: ["control", "option"],
      DefaultsKey.resize: ["control", "option", "command"],
    ])
    move = load(DefaultsKey.move)
    resize = load(DefaultsKey.resize)
    closestCorner = UserDefaults.standard.bool(forKey: DefaultsKey.closestCorner)
  }

  private func save(_ modifiers: Set<Modifier>, _ key: String) {
    UserDefaults.standard.set(modifiers.map(\.rawValue).sorted(), forKey: key)
    onChange(bindings)
  }
}

private enum DefaultsKey {
  static let move = "moveModifiers"
  static let resize = "resizeModifiers"
  static let closestCorner = "resizeFromClosestCorner"
}

private func flags(_ modifiers: Set<Modifier>) -> CGEventFlags {
  CGEventFlags(modifiers.map(\.flag))
}

private func load(_ key: String) -> Set<Modifier> {
  Set((UserDefaults.standard.stringArray(forKey: key) ?? []).compactMap(Modifier.init))
}
