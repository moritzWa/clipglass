// Run only inside the muted macOS test VM. Arguments: Clipglass PID, fixture dir.
import Cocoa
import ApplicationServices
setbuf(stdout, nil)

guard ProcessInfo.processInfo.environment["CLIP_VM_TEST"] == "1" else { fatalError("VM only") }
let app = AXUIElementCreateApplication(pid_t(CommandLine.arguments[1])!)
let fixtures = CommandLine.arguments[2]
func attr(_ e: AXUIElement, _ key: String) -> Any? {
    var result: CFTypeRef?
    guard AXUIElementCopyAttributeValue(e, key as CFString, &result) == .success else { return nil }
    return result
}
func nodes(_ e: AXUIElement, _ depth: Int = 0) -> [AXUIElement] {
    if depth > 12 { return [] }
    return [e] + ((attr(e, "AXChildren") as? [AXUIElement]) ?? []).flatMap { nodes($0, depth + 1) }
}
func label(_ e: AXUIElement) -> String { (attr(e, "AXDescription") as? String) ?? (attr(e, "AXTitle") as? String) ?? "" }
func images() -> [AXUIElement] { nodes(app).filter { label($0).hasPrefix("Image ") } }
func selected() -> String { images().filter { attr($0, "AXHelp") as? String == "Selected image" }.map(label).first ?? "" }
func wait(_ message: String, _ test: () -> Bool) {
    let deadline = Date().addingTimeInterval(5)
    while Date() < deadline {
        if test() { print("PASS: " + message); return }
        Thread.sleep(forTimeInterval: 0.025)
    }
    fatalError(message + "; selected=" + selected() + "; nodes=" + nodes(app).prefix(70).map { label($0) + " value=" + String(describing: attr($0, "AXValue")) }.joined(separator: " | "))
}
func key(_ code: CGKeyCode, _ flags: CGEventFlags = []) {
    for down in [true, false] {
        let e = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: down)!
        e.flags = flags
        e.post(tap: .cghidEventTap)
    }
    Thread.sleep(forTimeInterval: 0.07)
}
func text(_ value: String) {
    let chars = Array(value.utf16)
    for down in [true, false] {
        let e = CGEvent(keyboardEventSource: nil, virtualKey: 0, keyDown: down)!
        e.flags = []
        e.keyboardSetUnicodeString(stringLength: chars.count, unicodeString: chars)
        e.post(tap: .cghidEventTap)
    }
}
func openImages() { key(15, .maskCommand) }
func expect(_ number: Int) { wait("selected image " + String(number)) { selected().hasPrefix("Image " + String(number) + ":") } }
func activateReceiver() {
    guard let target = NSWorkspace.shared.runningApplications.first(where: { $0.executableURL?.lastPathComponent == "receiver" }),
          let window = (attr(AXUIElementCreateApplication(target.processIdentifier), "AXWindows") as? [AXUIElement])?.first else { return }
    AXUIElementPerformAction(window, kAXRaiseAction as CFString)
    var point = CGPoint.zero
    var size = CGSize.zero
    AXValueGetValue(attr(window, "AXPosition") as! AXValue, .cgPoint, &point)
    AXValueGetValue(attr(window, "AXSize") as! AXValue, .cgSize, &size)
    point.x += size.width / 2; point.y += size.height / 2
    for kind in [CGEventType.leftMouseDown, .leftMouseUp] {
        let e = CGEvent(mouseEventSource: nil, mouseType: kind, mouseCursorPosition: point, mouseButton: .left)!
        e.flags = []
        e.post(tap: .cghidEventTap)
    }
    Thread.sleep(forTimeInterval: 0.1)
}

if CommandLine.arguments.contains("--recovery") {
    let log = CommandLine.arguments.last!
    activateReceiver()
    wait("native recovery paste receiver active") { NSWorkspace.shared.frontmostApplication?.executableURL?.lastPathComponent == "receiver" }
    openImages()
    wait("both recovered images appear in grid") { images().count == 2 }
    text("2026-12-12_16-48-06")
    wait("historical recovered screenshot has name and Beeper attribution") {
        images().count == 1 && nodes(app).contains { (attr($0, "AXValue") as? String)?.contains("2026-12-12_16-48-06.png · Beeper") == true }
    }
    key(36)
    wait("recovered historical screenshot pastes from Shots, not the dead draft") {
        (try? String(contentsOfFile: log, encoding: .utf8).contains("/Shots/2026-12-12_16-48-06.png")) == true
    }
    openImages()
    wait("historical recovered image is now first") { selected().hasPrefix("Image 1:") && selected().contains("2026-12-12_16-48-06.png") }
    key(125); expect(2)
    key(36)
    wait("deleted new attachment pastes its retained original filename") {
        (try? String(contentsOfFile: log, encoding: .utf8).contains("volatile.png")) == true
    }
    openImages()
    wait("retained image becomes first without a duplicate") { images().count == 2 && selected().hasPrefix("Image 1: volatile.png") }
    print("PASS: real affected screenshot recovery, retained draft and native paste promotion")
    exit(0)
}

if CommandLine.arguments.contains("--refinements") {
    let log = CommandLine.arguments.last!
    func records() -> Int { ((try? String(contentsOfFile: log, encoding: .utf8)) ?? "").split(separator: "\n").count }
    activateReceiver()
    wait("native receiver active") { NSWorkspace.shared.frontmostApplication?.executableURL?.lastPathComponent == "receiver" }
    openImages()
    wait("Images opens") { images().count == 30 }
    text("grid-243")
    wait("footer shows selected filename and source app") {
        nodes(app).contains { (attr($0, "AXValue") as? String)?.contains("grid-243.png · Grid QA") == true }
    }
    precondition(!nodes(app).contains { (attr($0, "AXValue") as? String)?.contains("next image") == true })
    key(13, [.maskCommand, .maskShift])
    wait("history shortcut switches Images to All without hiding") {
        images().isEmpty && nodes(app).contains { attr($0, "AXValue") as? String == "All Types" }
    }
    openImages()
    wait("Images shortcut switches All to Images and preserves search") { images().count == 1 && selected().contains("grid-243.png") }
    let before = records()
    key(36)
    wait("actual paste received") { records() > before }
    openImages()
    wait("pasted image moves to front of unfiltered history") { selected().hasPrefix("Image 1:") && selected().contains("grid-243.png") && images().count == 30 }
    key(53)
    print("PASS: footer details, bidirectional shortcuts, actual paste promotion")
    exit(0)
}

if CommandLine.arguments.contains("--doubleclick") {
    let log = CommandLine.arguments.last!
    let before = (try! String(contentsOfFile: log, encoding: .utf8)).split(separator: "\n").count
    activateReceiver()
    wait("native receiver active") { NSWorkspace.shared.frontmostApplication?.executableURL?.lastPathComponent == "receiver" }
    openImages(); expect(1)
    let cell = images().first { label($0).contains("grid-243.png") }!
    var point = CGPoint.zero
    var size = CGSize.zero
    AXValueGetValue(attr(cell, "AXPosition") as! AXValue, .cgPoint, &point)
    AXValueGetValue(attr(cell, "AXSize") as! AXValue, .cgSize, &size)
    point.x += size.width / 2; point.y += size.height / 2
    for count in 1...2 {
        for kind in [CGEventType.leftMouseDown, .leftMouseUp] {
            let e = CGEvent(mouseEventSource: nil, mouseType: kind, mouseCursorPosition: point, mouseButton: .left)!
            e.setIntegerValueField(.mouseEventClickState, value: Int64(count))
            e.post(tap: .cghidEventTap)
        }
        Thread.sleep(forTimeInterval: 0.08)
    }
    wait("double-click pastes the clicked thumbnail") {
        guard let data = try? String(contentsOfFile: log, encoding: .utf8) else { return false }
        return data.split(separator: "\n").count > before && data.contains("grid-243.png")
    }
    exit(0)
}

if CommandLine.arguments.contains("--paste") {
    let log = CommandLine.arguments.last!
    activateReceiver()
    wait("native receiver is active before opening Images") { NSWorkspace.shared.frontmostApplication?.executableURL?.lastPathComponent == "receiver" }
    openImages(); expect(1)
    func scroll(_ amount: Int32) {
        Thread.sleep(forTimeInterval: 0.3)
        let e = CGEvent(scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 1, wheel1: amount, wheel2: 0, wheel3: 0)!
        e.location = CGPoint(x: 500, y: 400)
        e.post(tap: .cghidEventTap)
    }
    scroll(-80); expect(31)
    scroll(80); expect(1)
    text("grid-243")
    wait("selected known file for native paste") { images().count == 1 && selected().contains("grid-243.png") }
    key(36)
    wait("Return delivers the selected image file to the native receiver") {
        (try? String(contentsOfFile: log, encoding: .utf8).contains("grid-243.png")) == true
    }
    openImages(); expect(1)
    wait("paste resets the next opening to the first page") { images().count == 30 }
    key(125); expect(2)
    key(36)
    wait("Return delivers a copied PNG to the native receiver") {
        (try? String(contentsOfFile: log, encoding: .utf8).contains("image")) == true
    }
    precondition(NSPasteboard.general.data(forType: .png) == (try! Data(contentsOf: URL(fileURLWithPath: fixtures + "/grid-100.png"))), "pasted image bytes changed")
    print("PASS: scroll paging, native file/image paste, unchanged bytes and paste reset")
    exit(0)
}

key(53); key(53)
openImages()
wait("30 image previews visible") { images().count == 30 }
expect(1)
openImages()
wait("image shortcut does not toggle back to All") { images().count == 30 }
for _ in 0..<5 { key(125) }
expect(6)
key(124); expect(11)
key(123); expect(6)
key(126); expect(5)
for _ in 0..<26 { key(125) }
expect(31)
key(126); expect(30)
key(125); expect(31)
for _ in 0..<7 { key(121) }
expect(241)
wait("final partial page has three images beyond the old 200 limit") { images().count == 3 }
key(125); key(125); key(125); expect(243)
key(116); expect(211)

// Typing from grid navigation focuses search, without dropping its first letter.
text("grid-002")
wait("filename search narrows the grid") { images().count == 1 && selected().contains("grid-002.png") }
wait("search box and footer say the grid is filtered by text") {
    nodes(app).contains { attr($0, "AXPlaceholderValue") as? String == "Search text inside images" } &&
    nodes(app).contains { (attr($0, "AXValue") as? String)?.hasPrefix("Text matches for \"grid-002\" · 1–1") == true }
}
key(125)
key(49)
wait("Space opens the full preview") { images().isEmpty && nodes(app).contains { label($0).contains("Preview of grid-002.png") } }
key(53)
wait("Escape restores filtered grid") { images().count == 1 && selected().contains("grid-002.png") }
key(0, .maskCommand); text("no-such-grid-image")
wait("empty image search has no stale thumbnails") { images().isEmpty && nodes(app).contains { attr($0, "AXValue") as? String == "No images contain \"no-such-grid-image\" · clear the search to see every image" } }
key(53)
openImages()
wait("reopening clears search and resets to newest") { images().count == 30 && selected().hasPrefix("Image 1:") }
for _ in 0..<8 { key(125) }
let beforeCopy = selected()
let pb = NSPasteboard.general
pb.clearContents()
pb.setData(try! Data(contentsOf: URL(fileURLWithPath: fixtures + "/grid-100.png")), forType: .png)
Thread.sleep(forTimeInterval: 0.4)
precondition(selected() == beforeCopy, "background copy stole selection")
print("PASS: copy does not move selection while browsing")
key(53)
openImages(); expect(1)
key(125)
let image = images()[1]
precondition(AXUIElementPerformAction(image, kAXPressAction as CFString) == .success)
expect(2)
print("PASS: click selects a thumbnail")
key(53)
print("PASS: native grid keyboard, search, preview, paging and copy reset")
