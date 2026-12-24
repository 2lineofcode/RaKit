import AppKit
import AVFoundation
import ScreenCaptureKit

struct BenchmarkError: LocalizedError {
    let message: String
    init(_ message: String) { self.message = message }
    var errorDescription: String? { message }
}

final class Marker: NSObject, SCStreamOutput, @unchecked Sendable {
    enum Color { case green, magenta }
    struct Frame {
        let color: Color
        let tick: UInt64
    }
    private let lock = NSLock()
    private var frame: Frame?
    private var completeFrames = 0
    private var peakGreen = 0
    private var peakMagenta = 0
    func latest() -> Frame? { lock.withLock { frame } }
    func diagnostics() -> String {
        lock.withLock { "frames=\(completeFrames) marker_green=\(peakGreen) marker_magenta=\(peakMagenta)" }
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sample: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .screen, let buffer = sample.imageBuffer,
              let attachments = CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: false)
                  as? [[SCStreamFrameInfo: Any]],
              let info = attachments.first,
              let status = info[.status] as? Int,
              status == SCFrameStatus.complete.rawValue,
              let tick = (info[.displayTime] as? NSNumber)?.uint64Value
        else { return }
        CVPixelBufferLockBaseAddress(buffer, .readOnly)
        defer { CVPixelBufferUnlockBaseAddress(buffer, .readOnly) }
        guard let address = CVPixelBufferGetBaseAddress(buffer) else { return }
        let base = address.assumingMemoryBound(to: UInt8.self)
        let stride = CVPixelBufferGetBytesPerRow(buffer)
        let height = CVPixelBufferGetHeight(buffer)
        let width = CVPixelBufferGetWidth(buffer)
        var green = 0
        var magenta = 0
        for row in Swift.stride(from: 0, to: height / 2, by: 3) {
            for col in Swift.stride(from: 0, to: width / 2, by: 4) {
                let pixel = base + row * stride + col * 4
                let (b, g, r) = (Int(pixel[0]), Int(pixel[1]), Int(pixel[2]))
                if g > 130 && g - max(b, r) > 50 { green += 1 }
                if min(b, r) > 130 && min(b, r) - g > 50 { magenta += 1 }
            }
        }
        lock.withLock {
            completeFrames += 1
            peakGreen = max(green, peakGreen)
            peakMagenta = max(magenta, peakMagenta)
        }
        let color: Color
        if green >= 25 && green > 4 * magenta { color = .green }
        else if magenta >= 25 && magenta > 4 * green { color = .magenta }
        else { return }
        lock.withLock { frame = Frame(color: color, tick: tick) }
    }
}

func key(_ pid: pid_t, _ code: CGKeyCode) {
    for down in [true, false] {
        CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: down)?.postToPid(pid)
    }
}

func awaitMarker(
    _ marker: Marker, color: Marker.Color, after: UInt64 = 0, timeout: Int
) async throws -> UInt64 {
    for _ in 0..<timeout {
        if let frame = marker.latest(), frame.color == color, frame.tick >= after { return frame.tick }
        try await Task.sleep(for: .milliseconds(1))
    }
    throw BenchmarkError("Marker was not presented before the timeout (\(marker.diagnostics())).")
}

@MainActor
func measure(_ pid: pid_t, samples: Int) async throws {
    _ = NSApplication.shared
    _ = CGWindowListCopyWindowInfo(.optionOnScreenOnly, kCGNullWindowID)
    guard AXIsProcessTrusted(), CGPreflightScreenCaptureAccess() else {
        throw BenchmarkError("Accessibility and Screen Recording permissions are required.")
    }
    let element = AXUIElementCreateApplication(pid)
    _ = AXUIElementSetAttributeValue(element, kAXFrontmostAttribute as CFString, kCFBooleanTrue)
    let content = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: false)
    guard let window = content.windows.filter({ $0.owningApplication?.processID == pid && $0.windowLayer == 0 })
        .max(by: { $0.frame.width * $0.frame.height < $1.frame.width * $1.frame.height })
    else { throw BenchmarkError("A capturable benchmark window was not found.") }
    let config = SCStreamConfiguration()
    config.width = Int(window.frame.width)
    config.height = Int(window.frame.height)
    config.minimumFrameInterval = CMTime(value: 1, timescale: 120)
    config.pixelFormat = kCVPixelFormatType_32BGRA
    config.queueDepth = 3
    config.showsCursor = false
    let filter = SCContentFilter(desktopIndependentWindow: window)
    let stream = SCStream(filter: filter, configuration: config, delegate: nil)
    let marker = Marker()
    try stream.addStreamOutput(marker, type: .screen, sampleHandlerQueue: DispatchQueue(label: "rakit.benchmark.capture"))
    try await stream.startCapture()

    // "bench" is supplied by the isolated fixture profile, and runs the same TUI in both apps.
    for code: CGKeyCode in [11, 14, 45, 8, 4, 36] {
        key(pid, code)
        try await Task.sleep(for: .milliseconds(40))
    }

    do {
        _ = try await awaitMarker(marker, color: .magenta, timeout: 3000)
        var timebase = mach_timebase_info_data_t()
        mach_timebase_info(&timebase)
        var measurements: [Double] = []
        for index in 0..<(samples + 10) {
            try await Task.sleep(for: .milliseconds(35 + (index * 7919 % 67)))
            let stimulus = mach_absolute_time()
            key(pid, 0)
            let tick = try await awaitMarker(marker, color: index.isMultiple(of: 2) ? .green : .magenta, after: stimulus, timeout: 750)
            let ms = Double(tick - stimulus) * Double(timebase.numer) / Double(timebase.denom) / 1_000_000
            if index >= 10 { measurements.append(ms) }
        }
        try await stream.stopCapture()
        key(pid, 12)
        let sorted = measurements.sorted()
        let p50 = sorted.count.isMultiple(of: 2)
            ? (sorted[sorted.count / 2 - 1] + sorted[sorted.count / 2]) / 2 : sorted[sorted.count / 2]
        let p95 = sorted[Int(ceil(0.95 * Double(sorted.count))) - 1]
        print(String(format: "samples=%d p50_ms=%.3f p95_ms=%.3f min_ms=%.3f max_ms=%.3f",
                     sorted.count, p50, p95, sorted.first!, sorted.last!))
    } catch {
        try? await stream.stopCapture()
        throw error
    }
}

let arguments = CommandLine.arguments
guard (3...4).contains(arguments.count), let pid = pid_t(arguments[1]), pid > 1,
      let samples = Int(arguments[2]), (10...1000).contains(samples) else {
    fputs("Pemakaian: latency PID JUMLAH_SAMPEL [--quit]\n", stderr)
    exit(2)
}
let quit = arguments.count == 4 && arguments[3] == "--quit"
func terminateBenchmark() {
    if quit { _ = NSRunningApplication(processIdentifier: pid)?.terminate() }
}
do {
    try await measure(pid, samples: samples)
    terminateBenchmark()
} catch {
    terminateBenchmark()
    fputs("\(error.localizedDescription)\n", stderr)
    exit(1)
}
