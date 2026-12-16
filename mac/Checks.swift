import AppKit
import Carbon

func runChecks(editor: Editor, shortcuts: Shortcuts) {
  var failed = 0
  func check(_ pass: Bool, _ message: String) {
    print(pass ? "PASS" : "FAIL", message)
    if !pass { failed += 1 }
  }
  let win = editor.window
  let text = editor.text
  let pb = NSPasteboard.withUniqueName()
  editor.pasteboard = pb

  func snap(_ name: String) {
    let view = win.contentView!.superview!
    view.layoutSubtreeIfNeeded()
    view.displayIfNeeded()
    let path = URL(fileURLWithPath: CommandLine.arguments[2]).appendingPathComponent(name + ".png")
    if let rep = view.bitmapImageRepForCachingDisplay(in: view.bounds) {
      view.cacheDisplay(in: view.bounds, to: rep)
      try! rep.representation(using: .png, properties: [:])!.write(to: path)
    }
  }
  // Direct insertText calls in a single callback lack AppKit's event boundaries.
  text.undoManager?.groupsByEvent = false
  func input(_ string: String) {
    text.undoManager?.beginUndoGrouping()
    defer {
      text.breakUndoCoalescing()
      text.undoManager?.endUndoGrouping()
    }
    text.insertText(string, replacementRange: NSRange(location: NSNotFound, length: 0))
  }
  func key(_ code: UInt16, _ chars: String, _ mods: NSEvent.ModifierFlags = .command) {
    let e = NSEvent.keyEvent(
      with: .keyDown, location: .zero, modifierFlags: mods,
      timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: win.windowNumber,
      context: nil, characters: chars, charactersIgnoringModifiers: chars, isARepeat: false,
      keyCode: code)!
    NSApp.sendEvent(e)
  }
  check(shortcuts.index != nil, "native global hotkey \(shortcuts.title)")
  check(win.isKeyWindow && win.isVisible && win.firstResponder === text, "opens focused")
  check(
    !text.isRichText && !text.isAutomaticDashSubstitutionEnabled
      && !text.isAutomaticQuoteSubstitutionEnabled, "plain text")
  check(text.string.isEmpty, "fresh launch is empty")
  guard text.string.isEmpty else {
    NSApp.terminate(nil)
    return
  }
  // Drive just this app's Carbon event handler. No synthetic system key presses.
  func shortcutEvent(_ kind: Int) {
    guard let index = shortcuts.index else { return }
    var ref: EventRef?
    var value = EventHotKeyID(signature: 0x5144_4F43, id: UInt32(index + 1))
    guard
      CreateEvent(
        nil, OSType(kEventClassKeyboard), UInt32(kind),
        GetCurrentEventTime(), 0, &ref) == noErr, let ref = ref
    else {
      check(false, "create hotkey event")
      return
    }
    defer { ReleaseEvent(ref) }
    SetEventParameter(
      ref, EventParamName(kEventParamDirectObject), EventParamType(typeEventHotKeyID),
      MemoryLayout<EventHotKeyID>.size, &value)
    SendEventToEventTarget(ref, GetApplicationEventTarget())
  }
  shortcutEvent(kEventHotKeyPressed)
  shortcutEvent(kEventHotKeyPressed)
  check(!win.isVisible, "toggle hides and ignores auto-repeat")
  shortcutEvent(kEventHotKeyReleased)
  shortcutEvent(kEventHotKeyPressed)
  shortcutEvent(kEventHotKeyReleased)
  check(win.isVisible && win.firstResponder === text, "toggle restores editor focus")
  win.setContentSize(NSSize(width: 660, height: 400))
  snap("mac-empty")
  let sample =
    "请检查登录页的回归问题，先写失败测试，再修复。\n\n复现步骤\n1. 打开「账户设置」，切换到深色模式。\n2. 按 Esc 关闭弹窗，重新打开后检查焦点。\n\n运行 npm test -- --filter=\"login\"，保留原有断言。"
  input(sample)
  check(text.string == sample, "multiline Unicode + quotes")
  snap("mac-filled")
  key(0, "a")
  check(text.selectedRange().length == sample.utf16.count, "command A")
  input("临时替换")
  key(6, "z")
  check(text.string == sample, "undo")
  key(53, "\u{1b}", [])
  check(
    !win.isVisible && text.string == sample && pb.string(forType: .string) == nil,
    "Escape hides without copying")
  editor.show()
  text.setSelectedRange(NSRange(location: 0, length: 2))
  key(36, "\r")
  check(
    !win.isVisible && pb.string(forType: .string) == sample,
    "command return copies full text + hides")
  editor.show()
  text.setSelectedRange(NSRange(location: text.string.utf16.count, length: 0))
  input("\n👩🏿‍💻")
  text.undoManager?.beginUndoGrouping()
  key(36, "\r", [])
  text.undoManager?.endUndoGrouping()
  check(text.string.hasSuffix("👩🏿‍💻\n") && win.isVisible, "Enter only inserts a newline")
  let large = String(repeating: "中文 🧑‍💻  -- File A\n\tx = 5\n", count: 6500)
  text.selectAll(nil)
  input(large)
  editor.copyAll()
  check(pb.string(forType: .string) == large, "large text round trip \(large.utf8.count) bytes")
  editor.show()
  text.selectAll(nil)
  let longLine = String(repeating: "Long-line/数字/9876/ ", count: 4000) + " ok"
  input(longLine)
  key(36, "\r")
  check(!win.isVisible && pb.string(forType: .string) == longLine, "long unbroken line round trip")
  editor.show()
  text.selectAll(nil)
  let code =
    "请检查下方函数能否正确处理空数组。\n\n```ts\nexport function total(items: number[]): number {\n  // 计算订单总额\n  const sum = items.reduce((a, b) => a + b, 0)\n  return sum\n}\n```\n\n```python\nprint(\"总计\", 42)\n```"
  input(code)
  func styled(_ needle: String) -> Bool {
    let pos = (text.string as NSString).range(of: needle)
    guard pos.location != NSNotFound else { return false }
    return text.layoutManager?.temporaryAttribute(
      .foregroundColor, atCharacterIndex: pos.location, effectiveRange: nil) != nil
  }
  editor.highlight.render()
  check(
    styled("const") && styled("42") && styled("计算订单") && !styled("请检查"),
    "automatic mixed syntax styling")
  text.setSelectedRange(NSRange(location: 0, length: 0))
  text.scrollToBeginningOfDocument(nil)
  snap("mac-code")
  win.appearance = NSAppearance(named: .darkAqua)
  snap("mac-code-dark")
  win.appearance = NSAppearance(named: .aqua)
  let sel = (code as NSString).range(of: "total")
  text.setSelectedRange(sel)
  editor.setLanguage(Int(QD_PLAIN))
  check(
    !styled("const") && text.selectedRange() == sel,
    "switching off clears colors without moving selection")
  editor.setLanguage(Int(QD_AUTO))
  check(styled("const") && text.selectedRange() == sel, "switching back restores colors")
  input("subtotal")
  editor.highlight.render()
  key(6, "z")
  check(text.string == code, "undo survives recoloring")
  editor.highlight.render()
  key(36, "\r")
  // macOS may publish both the public UTF-8 type and its legacy NSString alias.
  let types = Set(pb.types ?? [])
  check(
    pb.string(forType: .string) == code && types.contains(.string)
      && types.isSubset(of: [.string, NSPasteboard.PasteboardType("NSStringPboardType")]),
    "highlighted code copies as plain text")
  editor.show()
  text.selectAll(nil)
  input("print('ok')\n# changed")
  editor.setLanguage(Int(QD_PYTHON))
  check(styled("print") && styled("# changed"), "manual Python")
  win.setContentSize(NSSize(width: 398, height: 230))
  editor.setLanguage(Int(QD_JAVA))
  snap("mac-language-small")
  check(
    editor.language.frame.maxX <= 244
      && editor.language.frame.width >= editor.language.intrinsicContentSize.width - 1,
    "language selector fits at minimum width")
  editor.setLanguage(Int(QD_AUTO))
  text.selectAll(nil)
  let manyRows =
    "const first = 1\n" + String(repeating: "  return sum(1, 2)\n", count: 2500) + "const last = 9"
  input(manyRows)
  text.scrollToBeginningOfDocument(nil)
  editor.highlight.render()
  check(styled("const first"), "viewport colors at beginning of long input")
  text.scrollToEndOfDocument(nil)
  check(styled("const last"), "viewport colors after scrolling to end")
  check(text.string == manyRows, "scrolling preserves source")
  editor.show()
  text.selectAll(nil)
  input(sample)
  win.setContentSize(NSSize(width: 360, height: 226))
  win.appearance = NSAppearance(named: .darkAqua)
  snap("mac-compact")
  win.performClose(nil)
  check(!win.isVisible && text.string == sample, "window close preserves only in memory")
  text.selectAll(nil)
  editor.show()
  let compact = #"{"id":9007199254740993,"id":"😀\u0041"}"#
  let pretty = "{\n  \"id\": 9007199254740993,\n  \"id\": \"😀\\u0041\"\n}"
  input(compact)
  let mods: NSEvent.ModifierFlags = [.command, .shift]
  key(3, "F", mods)
  check(text.string == pretty, "format full JSON with two spaces")
  key(6, "z")
  check(text.string == compact, "format undo in one step")
  let prefix = "请检查 📝\n"
  let suffix = "\n结束。"
  text.selectAll(nil)
  input(prefix + pretty + suffix)
  text.setSelectedRange(NSRange(location: prefix.utf16.count, length: pretty.utf16.count))
  key(46, "M", mods)
  check(
    text.string == prefix + compact + suffix && text.selectedRange().length == compact.utf16.count,
    "compact only selected JSON")
  key(40, "K", mods)
  check(
    win.title.contains("校验通过") && text.string == prefix + compact + suffix,
    "validate selection without rewriting")
  key(6, "z")
  check(text.string == prefix + pretty + suffix, "validation does not consume undo")
  text.selectAll(nil)
  let broken = "{\n  \"a\": 1,\n}"
  input(broken)
  text.setSelectedRange(NSRange(location: 1, length: 0))
  key(3, "F", mods)
  check(
    win.title.contains("第 3 行") && win.title.contains("第 1 列") && text.string == broken
      && text.selectedRange().location == 1,
    "invalid input reports position, preserves text and caret")
  snap("mac-json-error")
  text.selectAll(nil)
  input("a\nb\nc")
  text.setSelectedRange(NSRange(location: 0, length: 3))
  key(48, "\t", [])
  check(
    text.string == "  a\n  b\nc" && text.selectedRange() == NSRange(location: 0, length: 7),
    "tab indents selected lines")
  key(48, "\t", [.shift])
  check(
    text.string == "a\nb\nc" && text.selectedRange() == NSRange(location: 0, length: 3),
    "shift tab outdents selected lines")
  text.setSelectedRange(NSRange(location: 4, length: 0))
  key(48, "\t", [])
  check(
    text.string == "a\nb\n  c" && text.selectedRange() == NSRange(location: 6, length: 0),
    "tab inserts two spaces at caret")
  key(48, "\t", [.shift])
  check(
    text.string == "a\nb\nc" && text.selectedRange() == NSRange(location: 4, length: 0),
    "shift tab outdents the current line")
  text.selectAll(nil)
  input("one\ntwo\nthree")
  text.setSelectedRange(NSRange(location: 0, length: 13))
  key(34, "I", [.option, .shift])
  input("!")
  check(text.string == "one!\ntwo!\nthree!", "option-shift-I adds a cursor per line end")
  key(51, "\u{8}", [])
  check(text.string == "one\ntwo\nthree", "backspace edits every line")
  key(36, "\r", [])
  check(text.string == "one\n\ntwo\n\nthree\n", "return edits every line")
  key(53, "\u{1b}", [])
  check(win.isVisible, "escape ends multi-line editing without hiding")
  input("Z")
  check(text.string == "one\n\ntwo\n\nthree\nZ", "typing after escape edits one line")
  text.selectAll(nil)
  input("a\nb\nc")
  text.setSelectedRange(NSRange(location: 0, length: 5))
  key(34, "I", [.option, .shift])
  input("x")
  check(text.string == "ax\nbx\ncx", "multi-cursor typing")
  key(6, "z")
  check(text.string == "a\nb\nc", "multi-cursor edit undoes in one step")
  text.selectAll(nil)
  input("one\ntwo\nthree")
  text.setSelectedRange(NSRange(location: 0, length: 13))
  key(34, "I", [.option, .shift])
  key(123, "\u{F702}", [])
  input("?")
  check(text.string == "on?e\ntw?o\nthre?e", "arrow keys move every cursor and keep editing")
  key(124, "\u{F703}", [])
  input("!")
  check(text.string == "on?e!\ntw?o!\nthre?e!", "right arrow keeps multi-line editing")
  key(53, "\u{1b}", [])
  text.selectAll(nil)
  input("const live = 42")
  // Exercise the edit notification and delayed pass without forcing a render.
  DispatchQueue.main.asyncAfter(deadline: .now() + 0.14) {
    check(styled("const") && styled("42"), "normal editing automatically applies colors")
    if failed == 0 { print("ALL CHECKS PASSED") }
    pb.releaseGlobally()
    NSApp.terminate(nil)
  }
}
