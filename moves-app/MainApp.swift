import AppKit

@main
@MainActor
struct MovesApp {
  static func main() {
    let app = NSApplication.shared
    let delegate = AppDelegate()
    app.delegate = delegate
    app.run()
  }
}

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
  private let preferences = Preferences()
  private let accessibility = Accessibility()
  private let awake = ProcessInfo.processInfo.beginActivity(
    options: .userInitiatedAllowingIdleSystemSleep, reason: "Windows follow the pointer")
  private lazy var engine = DragEngine(bindings: preferences.bindings)
  private lazy var settings = SettingsWindow(
    preferences: preferences, accessibility: accessibility)

  func applicationDidFinishLaunching(_ notification: Notification) {
    NSApp.mainMenu = makeMainMenu()
    preferences.onChange = { [engine] in engine.update($0) }
    Task {
      if !accessibility.granted {
        settings.show()
      }
      await accessibility.waitUntilGranted()
      engine.start()
    }
  }

  func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows: Bool) -> Bool {
    settings.show()
    return false
  }

  private func makeMainMenu() -> NSMenu {
    let appMenu = NSMenu()
    appMenu.addItem(
      withTitle: "Close", action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w")
    appMenu.addItem(
      withTitle: "Quit Moves", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
    let item = NSMenuItem()
    item.submenu = appMenu
    let mainMenu = NSMenu()
    mainMenu.addItem(item)
    return mainMenu
  }
}
