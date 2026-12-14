import AppKit

struct Screenshot {
  let image: CGImage
  let frame: NSRect
}

final class Screenshots {
  private var windows: [FloatWindow] = []
  private var isCapturing = false

  func capture() {
    guard !isCapturing else { return }
    isCapturing = true
    Task {
      let screenshot = await takeScreenshot()
      isCapturing = false
      if let screenshot {
        add(screenshot)
      }
    }
  }

  private func add(_ screenshot: Screenshot) {
    let window = FloatWindow(screenshot: screenshot) { [weak self] in self?.close($0) }
    windows.append(window)
    window.show()
  }

  private func close(_ window: FloatWindow) {
    windows.removeAll { $0 === window }
    windows.last?.makeKey()
  }
}

private func takeScreenshot() async -> Screenshot? {
  let url = FileManager.default.temporaryDirectory
    .appendingPathComponent("fuwari-\(UUID().uuidString).png")
  let process = Process()
  process.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
  process.arguments = ["-x", "-i", "-o", url.path]
  await withCheckedContinuation { continuation in
    process.terminationHandler = { _ in continuation.resume() }
    if (try? process.run()) == nil {
      continuation.resume()
    }
  }
  defer { try? FileManager.default.removeItem(at: url) }
  guard let data = try? Data(contentsOf: url),
    let source = CGImageSourceCreateWithData(data as CFData, nil),
    let image = CGImageSourceCreateImageAtIndex(source, 0, nil)
  else { return nil }
  let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any]
  let pointsPerPixel = 72 / (properties?[kCGImagePropertyDPIWidth] as? Double ?? 72)
  let size = NSSize(
    width: Double(image.width) * pointsPerPixel, height: Double(image.height) * pointsPerPixel)
  let center =
    capturedRect(of: url).map {
      NSPoint(x: $0.midX, y: NSScreen.screens[0].frame.height - $0.midY)
    } ?? NSEvent.mouseLocation
  let origin = NSPoint(x: center.x - size.width / 2, y: center.y - size.height / 2)
  return Screenshot(image: image, frame: NSRect(origin: origin, size: size))
}

private func capturedRect(of url: URL) -> CGRect? {
  let name = "com.apple.metadata:kMDItemScreenCaptureGlobalRect"
  let size = getxattr(url.path, name, nil, 0, 0, 0)
  guard size > 0 else { return nil }
  var data = Data(count: size)
  _ = data.withUnsafeMutableBytes { getxattr(url.path, name, $0.baseAddress, size, 0, 0) }
  guard
    let values = try? PropertyListSerialization.propertyList(from: data, format: nil) as? [Double],
    values.count == 4
  else { return nil }
  return CGRect(x: values[0], y: values[1], width: values[2], height: values[3])
}
