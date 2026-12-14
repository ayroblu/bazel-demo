import AppKit
import hotkey

@main
struct FuwariApp {
  static func main() {
    let app = NSApplication.shared
    let delegate = AppDelegate()
    app.delegate = delegate
    app.run()
  }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
  private let preferences = Preferences()
  private let screenshots = Screenshots()
  private lazy var settings = SettingsWindow(preferences: preferences)
  private lazy var hotKey = HotKey { [weak self] in self?.capture() }
  private let statusItem = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
  private let captureItem = NSMenuItem(
    title: String(localized: "Capture"), action: #selector(capture), keyEquivalent: "")

  func applicationDidFinishLaunching(_ notification: Notification) {
    NSApp.mainMenu = makeMainMenu()
    statusItem.button?.image = NSImage(named: "MenuIcon")
    statusItem.menu = makeStatusMenu()
    preferences.onShortcutChange = { [weak self] in self?.updateHotKey() }
    updateHotKey()
    if !preferences.launchAtLogin,
      !UserDefaults.standard.bool(forKey: DefaultsKey.suppressLoginItemAlert)
    {
      promptToLaunchAtLogin()
    }
  }

  @objc private func capture() {
    screenshots.capture()
  }

  @objc private func showSettings() {
    settings.show()
  }

  @objc private func showAbout() {
    NSApp.orderFrontStandardAboutPanel(options: [.credits: credits])
    activateApp()
  }

  private func makeMainMenu() -> NSMenu {
    let appMenu = NSMenu()
    appMenu.addItem(
      withTitle: String(localized: "Preferences…"), action: #selector(showSettings),
      keyEquivalent: ",")
    appMenu.addItem(
      withTitle: String(localized: "Close"), action: #selector(NSWindow.performClose(_:)),
      keyEquivalent: "w")
    appMenu.addItem(
      withTitle: String(localized: "Quit Fuwari"), action: #selector(NSApplication.terminate(_:)),
      keyEquivalent: "q")
    let item = NSMenuItem()
    item.submenu = appMenu
    let mainMenu = NSMenu()
    mainMenu.addItem(item)
    return mainMenu
  }

  private func makeStatusMenu() -> NSMenu {
    let menu = NSMenu()
    menu.addItem(
      withTitle: String(localized: "About Fuwari…"), action: #selector(showAbout),
      keyEquivalent: "")
    menu.addItem(.separator())
    menu.addItem(
      withTitle: String(localized: "Preferences…"), action: #selector(showSettings),
      keyEquivalent: ",")
    menu.addItem(.separator())
    menu.addItem(captureItem)
    menu.addItem(.separator())
    menu.addItem(
      withTitle: String(localized: "Quit Fuwari"), action: #selector(NSApplication.terminate(_:)),
      keyEquivalent: "q")
    return menu
  }

  private func updateHotKey() {
    if let shortcut = preferences.shortcut, !preferences.isRecording {
      _ = hotKey.register(shortcut)
    } else {
      hotKey.unregister()
    }
    captureItem.keyEquivalent = preferences.shortcut.map(keyEquivalent) ?? ""
    captureItem.keyEquivalentModifierMask = NSEvent.ModifierFlags(
      rawValue: preferences.shortcut?.modifiers ?? 0)
  }

  private func promptToLaunchAtLogin() {
    let alert = NSAlert()
    alert.messageText = String(localized: "Launch Fuwari on system startup?")
    alert.informativeText = String(
      localized: "You can change this setting in the Preferences if you want.")
    alert.addButton(withTitle: String(localized: "Launch on system startup"))
    alert.addButton(withTitle: String(localized: "Don't Launch"))
    alert.showsSuppressionButton = true
    activateApp()
    if alert.runModal() == .alertFirstButtonReturn {
      preferences.launchAtLogin = true
    }
    if alert.suppressionButton?.state == .on {
      UserDefaults.standard.set(true, forKey: DefaultsKey.suppressLoginItemAlert)
    }
  }
}

func activateApp() {
  let configuration = NSWorkspace.OpenConfiguration()
  configuration.activates = true
  NSWorkspace.shared.openApplication(
    at: Bundle.main.bundleURL, configuration: configuration, completionHandler: nil)
}

private let credits = NSAttributedString(
  string: "github.com/kentya6/Fuwari",
  attributes: [
    .link: URL(string: "https://github.com/kentya6/Fuwari")!,
    .font: NSFont.systemFont(ofSize: NSFont.smallSystemFontSize),
  ])

private func keyEquivalent(_ shortcut: Shortcut) -> String {
  if shortcut.key == "Space" {
    return " "
  }
  if shortcut.key.count > 1, let number = Int(shortcut.key.dropFirst()),
    let scalar = UnicodeScalar(NSF1FunctionKey + number - 1)
  {
    return String(scalar)
  }
  return shortcut.key.lowercased()
}
