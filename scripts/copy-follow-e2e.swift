// VM-only native regression. Args: Clipglass PID, receiver paste log.
// Use a fresh synthetic HOME, history Cmd+Shift+W (keycode 13).
import Cocoa
import ApplicationServices
setbuf(stdout, nil)
precondition(ProcessInfo.processInfo.environment["CLIP_VM_TEST"] == "1", "VM only")
let app = AXUIElementCreateApplication(pid_t(CommandLine.arguments[1])!)
let log = CommandLine.arguments[2]
let pb = NSPasteboard.general
func attr(_ e: AXUIElement, _ key: String) -> Any? {
    var value: CFTypeRef?
    AXUIElementCopyAttributeValue(e, key as CFString, &value)
    return value
}
func nodes(_ e: AXUIElement, _ depth: Int = 0) -> [AXUIElement] {
    if depth > 12 { return [] }
    return [e] + ((attr(e, "AXChildren") as? [AXUIElement]) ?? []).flatMap { nodes($0, depth + 1) }
}
func preview() -> String {
    nodes(app).first { attr($0, "AXRole") as? String == "AXTextArea" }.flatMap { attr($0, "AXValue") as? String } ?? ""
}
func wait(_ name: String, _ check: () -> Bool) {
    let deadline = Date().addingTimeInterval(6)
    while Date() < deadline {
        if check() { print("PASS: " + name); return }
        RunLoop.current.run(until: Date().addingTimeInterval(0.025))
    }
    print("FAIL: " + name + "; preview=" + preview() + "; clipboard=" + (pb.string(forType: .string) ?? "nil"))
    exit(1)
}
func key(_ code: CGKeyCode, _ flags: CGEventFlags = []) {
    for down in [true, false] {
        let e = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: down)!
        e.flags = flags
        e.post(tap: .cghidEventTap)
    }
    Thread.sleep(forTimeInterval: 0.08)
}
func copy(_ value: String) {
    // Same clear + writeObjects transaction as TRex 2.0.0.
    pb.clearContents()
    precondition(pb.writeObjects([value as NSString]))
}
func type(_ value: String) {
    let chars = Array(value.utf16)
    for down in [true, false] {
        let e = CGEvent(keyboardEventSource: nil, virtualKey: 0, keyDown: down)!
        e.flags = []
        e.keyboardSetUnicodeString(stringLength: chars.count, unicodeString: chars)
        e.post(tap: .cghidEventTap)
    }
    Thread.sleep(forTimeInterval: 0.15)
}
func activateReceiver() {
    wait("receiver registered") { NSWorkspace.shared.runningApplications.contains { $0.executableURL?.lastPathComponent == "receiver" } }
    let receiver = NSWorkspace.shared.runningApplications.first { $0.executableURL?.lastPathComponent == "receiver" }!
    receiver.activate(options: [])
    AXUIElementSetAttributeValue(AXUIElementCreateApplication(receiver.processIdentifier), kAXFrontmostAttribute as CFString, kCFBooleanTrue)
    let window = (attr(AXUIElementCreateApplication(receiver.processIdentifier), "AXWindows") as! [AXUIElement])[0]
    AXUIElementPerformAction(window, kAXRaiseAction as CFString)
    var point = CGPoint.zero, size = CGSize.zero
    AXValueGetValue(attr(window, "AXPosition") as! AXValue, .cgPoint, &point)
    AXValueGetValue(attr(window, "AXSize") as! AXValue, .cgSize, &size)
    point.x += size.width / 2; point.y += size.height / 2
    for kind in [CGEventType.leftMouseDown, .leftMouseUp] {
        let e = CGEvent(mouseEventSource: nil, mouseType: kind, mouseCursorPosition: point, mouseButton: .left)!
        e.flags = []
        e.post(tap: .cghidEventTap)
    }
    wait("receiver focused") { NSWorkspace.shared.frontmostApplication?.processIdentifier == receiver.processIdentifier }
}
func open(_ expected: String) {
    activateReceiver()
    key(13, [.maskCommand, .maskShift])
    wait("opened latest " + expected) { preview() == expected }
}
func pasted(_ value: String) {
    let before = (try? String(contentsOfFile: log, encoding: .utf8)) ?? ""
    key(36)
    wait("native receiver pasted " + value) {
        let after = (try? String(contentsOfFile: log, encoding: .utf8)) ?? ""
        return after.dropFirst(before.count) == "text\t" + value.debugDescription + "\n"
    }
}

copy("old sentinel")
Thread.sleep(forTimeInterval: 0.2)
open("old sentinel")
copy("Paused\n3")
wait("open idle history follows OCR copy") { preview() == "Paused\n3" }
pasted("Paused\n3")

open(pb.string(forType: .string)!)
copy("immediate OCR")
pasted("immediate OCR")

open("immediate OCR")
key(125); key(126)
wait("explicitly returned to top") { preview() == "immediate OCR" }
copy("background after navigation")
Thread.sleep(forTimeInterval: 0.2)
precondition(preview() == "immediate OCR", "navigation pins even row zero")
pasted("immediate OCR")

open("immediate OCR")
key(125)
let older = preview()
precondition(older != "immediate OCR" && !older.isEmpty)
copy("background while browsing")
Thread.sleep(forTimeInterval: 0.2)
precondition(preview() == older, "older selection stays pinned")
key(53)
open("background while browsing")
key(124)
copy("background during preview")
Thread.sleep(forTimeInterval: 0.2)
precondition(preview() == "background while browsing", "expanded preview stays pinned")
key(53); key(53)
open("background during preview")
key(125); key(126); key(7)
copy("background with a mark")
Thread.sleep(forTimeInterval: 0.2)
precondition(preview() == "background during preview", "marked selection stays pinned")
pasted("background during preview")
open("background during preview")
type("old sentinel")
wait("search selected old text") { preview() == "old sentinel" }
copy("background during search")
Thread.sleep(forTimeInterval: 0.2)
precondition(preview() == "old sentinel", "search stays pinned")
pasted("old sentinel")
print("PASS: copy-follow regression complete")
