import AppKit
import Carbon
import Foundation

struct Failure: LocalizedError {
    let message: String
    init(_ message: String) { self.message = message }
    var errorDescription: String? { message }
}

func property(_ source: TISInputSource, _ key: CFString) -> AnyObject? {
    guard let pointer = TISGetInputSourceProperty(source, key) else { return nil }
    return Unmanaged<AnyObject>.fromOpaque(pointer).takeUnretainedValue()
}

func source(_ id: String) -> TISInputSource? {
    let sources = TISCreateInputSourceList([kTISPropertyInputSourceID: id] as CFDictionary, true)
        .takeRetainedValue() as NSArray
    return (sources as? [TISInputSource])?.first
}

func waitFor(_ message: String, seconds: Double = 4, _ ready: () -> Bool) throws {
    let end = Date().addingTimeInterval(seconds)
    repeat {
        if ready() { return }
        RunLoop.current.run(until: Date().addingTimeInterval(0.05))
    } while Date() < end
    throw Failure(message)
}

func key(_ pid: pid_t, _ code: CGKeyCode, flags: CGEventFlags = [], activateIME: Bool = false) {
    for down in [true, false] {
        let event = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: down)
        event?.flags = flags
        if activateIME && NSWorkspace.shared.frontmostApplication?.processIdentifier == pid {
            event?.post(tap: .cghidEventTap)
        } else {
            event?.postToPid(pid)
        }
    }
    RunLoop.current.run(until: Date().addingTimeInterval(0.09))
}

func windows() -> [[String: Any]] {
    CGWindowListCopyWindowInfo(.optionAll, kCGNullWindowID) as? [[String: Any]] ?? []
}

func rect(_ window: [String: Any]) -> CGRect? {
    guard let bounds = window[kCGWindowBounds as String] as? NSDictionary else { return nil }
    return CGRect(dictionaryRepresentation: bounds)
}

func verify(bundle: String) throws {
    guard AXIsProcessTrusted() else { throw Failure("Accessibility permission is required.") }
    guard let abc = source("com.apple.keylayout.ABC"),
          let scim = source("com.apple.inputmethod.SCIM"),
          let pinyin = source("com.apple.inputmethod.SCIM.ITABC")
    else { throw Failure("ABC and Simplified Pinyin input sources are required.") }
    let current = TISCopyCurrentKeyboardInputSource().takeRetainedValue()
    var newlyEnabled: [TISInputSource] = []
    defer {
        TISSelectInputSource(current)
        for item in newlyEnabled.reversed() { TISDisableInputSource(item) }
    }
    guard TISSelectInputSource(abc) == noErr else { throw Failure("Could not select ABC.") }

    let root = FileManager.default.temporaryDirectory.appendingPathComponent("rakit-ime-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: root, withIntermediateDirectories: false)
    defer { try? FileManager.default.removeItem(at: root) }
    try """
    unset HISTFILE
    PROMPT='ime %# '
    function probe() {
      printf '\\033[2J\\033[H'
      : > "$HOME/waiting"
      IFS= read -rs line
      [[ $line == "é" ]] && : > "$HOME/accent"
      [[ $line == "你好" ]] && : > "$HOME/cjk"
      return 0
    }
    : > "$HOME/ready"
    """.write(to: root.appendingPathComponent(".zshrc"), atomically: true, encoding: .utf8)
    guard NSRunningApplication.runningApplications(withBundleIdentifier: "dev.rakit.native.dev").isEmpty else {
        throw Failure("Close other RaKit Native instances before running the IME fixture.")
    }
    let launcher = Process()
    launcher.executableURL = URL(fileURLWithPath: "/usr/bin/open")
    launcher.arguments = [
        "-n", "-a", URL(fileURLWithPath: bundle).standardizedFileURL.path,
        "--env", "HOME=\(root.path)", "--env", "ZDOTDIR=\(root.path)",
        "--env", "RAKIT_DATA_DIR=\(root.appendingPathComponent("data").path)",
    ]
    try launcher.run()
    launcher.waitUntilExit()
    guard launcher.terminationStatus == 0 else { throw Failure("Could not launch the RaKit Native bundle.") }
    var running: NSRunningApplication?
    try waitFor("The native bundle was not registered with Launch Services.") {
        running = NSRunningApplication.runningApplications(withBundleIdentifier: "dev.rakit.native.dev").first
        return running != nil
    }
    let app = running!
    let pid = app.processIdentifier
    defer {
        _ = app.terminate()
        try? waitFor("Quit timed out", seconds: 4) { app.isTerminated }
    }
    let exists = { (name: String) in FileManager.default.fileExists(atPath: root.appendingPathComponent(name).path) }
    var appRect: CGRect?
    try waitFor("The isolated zsh or native window did not start.", seconds: 10) {
        appRect = windows().first {
            ($0[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value == pid
                && ($0[kCGWindowLayer as String] as? NSNumber)?.intValue == 0
        }.flatMap(rect)
        return exists("ready") && appRect != nil
    }
    func startProbe() throws {
        try? FileManager.default.removeItem(at: root.appendingPathComponent("waiting"))
        for code: CGKeyCode in [35, 15, 31, 11, 14, 36] { key(pid, code) } // probe
        try waitFor("zsh did not enter the input fixture.") { exists("waiting") }
    }
    try startProbe()
    key(pid, 14, flags: .maskAlternate)
    guard !exists("accent") else { throw Failure("Dead key committed before receiving the base letter.") }
    key(pid, 14)
    key(pid, 36)
    try waitFor("Option-E followed by E did not reach zsh as é.") { exists("accent") }
    print("dead_key=pass accent=pass")

    try startProbe()
    for item in [scim, pinyin] where property(item, kTISPropertyInputSourceIsEnabled) as? Bool != true {
        guard TISEnableInputSource(item) == noErr else { throw Failure("Could not enable Pinyin temporarily.") }
        newlyEnabled.append(item)
    }
    _ = NSRunningApplication(processIdentifier: pid)?.activate()
    try waitFor("The native app could not become the active IME client.") {
        NSWorkspace.shared.frontmostApplication?.processIdentifier == pid
    }
    guard TISSelectInputSource(pinyin) == noErr else { throw Failure("Could not select Simplified Pinyin.") }
    try waitFor("Pinyin is not the current input mode.") {
        let selected = TISCopyCurrentKeyboardInputSource().takeRetainedValue()
        return property(selected, kTISPropertyInputSourceID) as? String == "com.apple.inputmethod.SCIM.ITABC"
    }
    let candidateOwners = ["inputmethod", "input method", "pinyin", "scim", "textinput"]
    for code: CGKeyCode in [45, 34, 4, 0, 31] { key(pid, code, activateIME: true) } // nihao
    var candidate: CGRect?
    try waitFor("The Pinyin candidate window was not found.") {
        candidate = windows().first { window in
            guard (window[kCGWindowIsOnscreen as String] as? Bool) == true,
                  let frame = rect(window), frame.width > 45, frame.height > 16 else { return false }
            let owner = (window[kCGWindowOwnerName as String] as? String ?? "").lowercased()
            return candidateOwners.contains { owner.contains($0) }
        }.flatMap(rect)
        return candidate != nil
    }
    let relative = candidate!.origin - appRect!.origin
    guard (-16...135).contains(relative.x), (16...150).contains(relative.y) else {
        throw Failure("Pinyin candidate window is outside the first-cell anchor area (\(relative.x), \(relative.y)).")
    }
    key(pid, 18, activateIME: true)
    _ = TISSelectInputSource(abc)
    key(pid, 36)
    try waitFor("The selected Pinyin candidate did not reach zsh as 你好.") { exists("cjk") }
    print("pinyin=pass candidate_offset_pt=\(Int(relative.x)),\(Int(relative.y))")
}

extension CGPoint {
    static func - (left: CGPoint, right: CGPoint) -> CGPoint {
        CGPoint(x: left.x - right.x, y: left.y - right.y)
    }
}

guard CommandLine.arguments.count == 2 else {
    fputs("Pemakaian: ime-smoke BUNDEL_RAKIT_NATIVE\n", stderr)
    exit(2)
}
do {
    try verify(bundle: CommandLine.arguments[1])
} catch {
    fputs("\(error.localizedDescription)\n", stderr)
    exit(1)
}
