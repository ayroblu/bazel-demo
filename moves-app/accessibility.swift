import AppKit
import Observation

@MainActor
@Observable
final class Accessibility {
  private(set) var granted = AXIsProcessTrusted()

  func request() {
    AXIsProcessTrustedWithOptions(["AXTrustedCheckOptionPrompt": true] as CFDictionary)
  }

  func waitUntilGranted() async {
    while !AXIsProcessTrusted() {
      try? await Task.sleep(for: .seconds(1))
    }
    granted = true
  }
}
