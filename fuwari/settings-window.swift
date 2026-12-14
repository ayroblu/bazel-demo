import AppKit
import SwiftUI

final class SettingsWindow: NSObject, NSWindowDelegate {
  private let preferences: Preferences
  private lazy var window = makeWindow()

  init(preferences: Preferences) {
    self.preferences = preferences
  }

  func show() {
    window.makeKeyAndOrderFront(nil)
    activateApp()
  }

  func windowWillClose(_ notification: Notification) {
    preferences.stopRecording()
  }

  private func makeWindow() -> NSWindow {
    let controller = NSHostingController(rootView: SettingsView(preferences: preferences))
    let window = NSWindow(contentViewController: controller)
    window.title = String(localized: "Preferences")
    window.styleMask = [.titled, .closable]
    window.isReleasedWhenClosed = false
    window.delegate = self
    window.center()
    return window
  }
}

private struct SettingsView: View {
  @Bindable var preferences: Preferences
  @AppStorage(DefaultsKey.movingOpacity) private var movingOpacity = 1.0

  var body: some View {
    Form {
      Section("Behavior") {
        Toggle("Launch on Login", isOn: $preferences.launchAtLogin)
        LabeledContent("Opacity when moving") {
          HStack {
            Slider(value: $movingOpacity).frame(width: 160)
            Text(verbatim: "\(Int(movingOpacity * 100))%")
              .monospacedDigit()
              .frame(width: 40, alignment: .trailing)
          }
        }
      }
      Section("Shortcuts") {
        LabeledContent("Capture") {
          Button {
            if preferences.isRecording {
              preferences.stopRecording()
            } else {
              preferences.startRecording()
            }
          } label: {
            Text(recorderTitle).frame(minWidth: 110)
          }
          if preferences.shortcut != nil, !preferences.isRecording {
            Button("Clear") { preferences.shortcut = nil }
          }
        }
      }
    }
    .formStyle(.grouped)
    .frame(width: 460)
    .fixedSize()
  }

  private var recorderTitle: String {
    if preferences.isRecording {
      return String(localized: "Type shortcut…")
    }
    return preferences.shortcut?.description ?? String(localized: "Record Shortcut")
  }
}
