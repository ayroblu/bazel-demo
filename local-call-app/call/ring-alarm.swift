import AlarmKit
import Foundation
import Log
import SwiftUI

enum RingAlarm {
  static func authorize() async {
    guard #available(iOS 26.1, *) else { return }
    do {
      let state = try await AlarmManager.shared.requestAuthorization()
      log("ring alarm authorization", String(describing: state))
    } catch {
      log("ring alarm authorization failed", error)
    }
  }

  static func ring(from name: String) async -> Bool {
    guard #available(iOS 26.1, *) else { return false }
    let manager = AlarmManager.shared
    guard manager.authorizationState == .authorized else {
      log("ring alarm not authorized", String(describing: manager.authorizationState))
      return false
    }
    if let alarms = try? manager.alarms, !alarms.isEmpty {
      log("ring alarm already set", alarms.count)
      return true
    }
    let title = LocalizedStringResource(String.LocalizationValue("Ring from \(name)"))
    let attributes = AlarmAttributes<RingMetadata>(
      presentation: AlarmPresentation(alert: AlarmPresentation.Alert(title: title)),
      tintColor: .blue)
    let configuration = AlarmManager.AlarmConfiguration<RingMetadata>.alarm(
      schedule: .fixed(Date().addingTimeInterval(leadSeconds)), attributes: attributes)
    do {
      let alarm = try await manager.schedule(id: UUID(), configuration: configuration)
      log("ring alarm scheduled", alarm.id.uuidString, name)
      return true
    } catch {
      log("ring alarm failed to schedule", error)
      return false
    }
  }

  private static let leadSeconds: TimeInterval = 1
}

@available(iOS 26.0, *)
nonisolated struct RingMetadata: AlarmMetadata {}
