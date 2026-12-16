import AppKit
import SwiftUI

@MainActor
final class SettingsWindow {
  private let preferences: Preferences
  private let accessibility: Accessibility
  private lazy var window = makeWindow()

  init(preferences: Preferences, accessibility: Accessibility) {
    self.preferences = preferences
    self.accessibility = accessibility
  }

  func show() {
    window.makeKeyAndOrderFront(nil)
    NSApp.activate()
  }

  private func makeWindow() -> NSWindow {
    let view = SettingsView(preferences: preferences, accessibility: accessibility)
    let controller = NSHostingController(rootView: view)
    let window = NSWindow(contentViewController: controller)
    window.title = "Moves"
    window.styleMask = [.titled, .closable]
    window.isReleasedWhenClosed = false
    window.setContentSize(controller.view.fittingSize)
    window.center()
    return window
  }
}

private struct SettingsView: View {
  @Bindable var preferences: Preferences
  let accessibility: Accessibility

  var body: some View {
    Form {
      if !accessibility.granted {
        Section {
          LabeledContent("Moves needs Accessibility access to move windows.") {
            Button("Grant Access…") { accessibility.request() }
          }
        }
      }
      Section("Hold these keys and move the pointer") {
        LabeledContent("Move the window") {
          ModifierPicker(selection: $preferences.move)
        }
        LabeledContent("Resize the window") {
          ModifierPicker(selection: $preferences.resize)
        }
        Toggle("Resize from the closest corner", isOn: $preferences.closestCorner)
      }
      Section {
        Toggle("Launch at login", isOn: $preferences.launchAtLogin)
        LabeledContent("Moves keeps running after this window closes.") {
          Button("Quit Moves") { NSApp.terminate(nil) }
        }
      }
    }
    .formStyle(.grouped)
    .frame(width: 460)
    .fixedSize()
  }
}

private struct ModifierPicker: View {
  @Binding var selection: Set<Modifier>

  var body: some View {
    HStack(spacing: 4) {
      ForEach(Modifier.allCases) { modifier in
        Toggle(modifier.symbol, isOn: isOn(modifier))
          .toggleStyle(.button)
      }
    }
  }

  private func isOn(_ modifier: Modifier) -> Binding<Bool> {
    Binding(
      get: { selection.contains(modifier) },
      set: { on in
        if on {
          selection.insert(modifier)
        } else {
          selection.remove(modifier)
        }
      })
  }
}
