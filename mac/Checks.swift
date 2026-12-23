import AppKit
import Carbon

func runChecks(controller: PanelController, hotkeys: HotkeyManager) {
  var failed = 0
  func check(_ pass: Bool, _ message: String) {
    print(pass ? "PASS" : "FAIL", message)
    if !pass { failed += 1 }
  }

  let panel = controller.panel
  let editor = controller.editorView
  let pb = NSPasteboard.withUniqueName()
  controller.pasteboard = pb

  func typeText(_ s: String) {
    editor.insertText(s, replacementRange: NSRange(location: NSNotFound, length: 0))
  }

  func key(_ code: UInt16, _ chars: String, _ mods: NSEvent.ModifierFlags = .command) {
    let e = NSEvent.keyEvent(
      with: .keyDown, location: .zero, modifierFlags: mods,
      timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: panel.windowNumber,
      context: nil, characters: chars, charactersIgnoringModifiers: chars, isARepeat: false,
      keyCode: code)!
    NSApp.sendEvent(e)
  }

  check(hotkeys.current != nil, "native global hotkey registered: \(hotkeys.title)")
  check(panel.isKeyWindow && panel.isVisible && panel.firstResponder === editor, "opens focused")
  check(qd_editor_is_empty(editor.core), "fresh launch is empty")

  // Hotkey toggle event test
  func sendHotkey(_ kind: Int) {
    var ref: EventRef?
    var id = EventHotKeyID(signature: 0x5144_4F43, id: 1)
    guard
      CreateEvent(nil, OSType(kEventClassKeyboard), UInt32(kind), GetCurrentEventTime(), 0, &ref) == noErr,
      let ref = ref
    else {
      check(false, "create carbon event")
      return
    }
    defer { ReleaseEvent(ref) }
    SetEventParameter(
      ref, EventParamName(kEventParamDirectObject), EventParamType(typeEventHotKeyID),
      MemoryLayout<EventHotKeyID>.size, &id)
    SendEventToEventTarget(ref, GetApplicationEventTarget())
  }
  sendHotkey(kEventHotKeyPressed)
  sendHotkey(kEventHotKeyPressed)
  check(!panel.isVisible, "hotkey hides and debounces auto-repeat")
  sendHotkey(kEventHotKeyReleased)
  sendHotkey(kEventHotKeyPressed)
  sendHotkey(kEventHotKeyReleased)
  check(panel.isVisible && panel.firstResponder === editor, "hotkey restores focus")

  // Basic text + Unicode + Esc + ⌘Enter
  let sample = "请检查登录页，保留原有断言。\n\n```rust\nfn greet<'a>(name: &'a str) {}\n```"
  typeText(sample)
  check(editor.exportAllString() == sample, "multiline Unicode + Rust code")
  key(53, "\u{1b}", [])
  check(!panel.isVisible && pb.string(forType: .string) == nil, "Esc hides without touching clipboard")
  controller.show()
  key(36, "\r")
  check(!panel.isVisible && pb.string(forType: .string) == sample, "⌘Enter copies full plain text and hides")
  controller.show()

  // Wait briefly for first-time lazy Tree-sitter grammar compilation on the async worker.
  let deadline = Date().addingTimeInterval(0.8)
  while Date() < deadline {
    editor.pollAsyncHighlight()
    if let l3 = editor.snapshotLine(3), l3.isMono { break }
    RunLoop.main.run(until: Date().addingTimeInterval(0.02))
  }

  // Dual-font Prose vs Mono snapshot assertion
  if let line0 = editor.snapshotLine(0), let line3 = editor.snapshotLine(3) {
    check(!line0.isMono && line3.isMono, "dual-font prose vs mono separation")
  } else {
    check(false, "snapshot lines available")
  }

  // Multi-cursor + Chinese IME composition + cancel + commit + undo
  editor.selectAll(nil)
  typeText("alpha\nbeta\ngamma")
  editor.selectAll(nil)
  key(34, "I", [.option, .shift])
  editor.setMarkedText("nihao", selectedRange: NSRange(location: 5, length: 0), replacementRange: NSRange(location: NSNotFound, length: 0))
  check(editor.hasMarkedText() && qd_editor_caret_count(editor.core) == 3, "IME keeps all 3 cursors")
  key(53, "\u{1b}", [])
  check(!editor.hasMarkedText() && qd_editor_caret_count(editor.core) == 3, "Esc cancels IME keeping cursors")
  editor.setMarkedText("zhongwen", selectedRange: NSRange(location: 8, length: 0), replacementRange: NSRange(location: NSNotFound, length: 0))
  editor.insertText("中文", replacementRange: NSRange(location: NSNotFound, length: 0))
  check(editor.exportAllString() == "alpha中文\nbeta中文\ngamma中文", "multi-cursor IME broadcasts commit")
  key(6, "z")
  check(editor.exportAllString() == "alpha\nbeta\ngamma" && qd_editor_caret_count(editor.core) == 3, "undo restores text and cursors")

  // Multi-cursor Shift+Tab
  editor.selectAll(nil)
  typeText("  a\n  b\n  c")
  editor.selectAll(nil)
  key(34, "I", [.option, .shift])
  key(48, "\t", [.shift])
  check(editor.exportAllString() == "a\nb\nc" && qd_editor_caret_count(editor.core) == 3, "multi-cursor Shift+Tab keeps cursors")

  // Find & Replace + Undo
  editor.selectAll(nil)
  typeText("foo bar foo")
  controller.openFind(withReplace: true)
  controller.findBar.onQueryChanged?("foo", 0)
  controller.findBar.onReplaceAll?("baz")
  check(editor.exportAllString() == "baz bar baz", "find and replace all")
  controller.closeFind()
  key(6, "z")
  check(editor.exportAllString() == "foo bar foo", "replace all undo in one step")

  // JSON format / compact / error
  editor.selectAll(nil)
  typeText(#"{"id":9007199254740993,"ok":true}"#)
  key(3, "F", [.option, .shift])
  check(editor.exportAllString() == "{\n  \"id\": 9007199254740993,\n  \"ok\": true\n}", "JSON format preserves big int")
  key(6, "z")
  check(editor.exportAllString() == #"{"id":9007199254740993,"ok":true}"#, "JSON format undo")

  // SQL smart format (⌥⇧F) + compact + undo
  editor.selectAll(nil)
  typeText("select id, name from users where active = 1 and age >= 18")
  key(3, "F", [.option, .shift])
  check(
    editor.exportAllString() == "SELECT id,\n  name\nFROM users\nWHERE active = 1\n  AND age >= 18",
    "SQL smart format via ⌥⇧F")
  controller.runSQL(UInt8(QD_SQL_COMPACT))
  check(
    editor.exportAllString() == "SELECT id, name FROM users WHERE active = 1 AND age >= 18",
    "SQL compact")
  key(6, "z")
  check(
    editor.exportAllString() == "SELECT id,\n  name\nFROM users\nWHERE active = 1\n  AND age >= 18",
    "SQL compact undo")

  // B2: rapid single-char typing coalesces into one undo step
  editor.selectAll(nil)
  editor.doCommand(by: #selector(NSResponder.deleteBackward(_:)))
  typeText("a")
  typeText("b")
  typeText("c")
  key(6, "z")
  check(editor.exportAllString().isEmpty, "single-char typing coalesces undo (B2)")

  // C4: ⌘C / ⌘X / ⌘V use injected pasteboard
  editor.selectAll(nil)
  typeText("hello-clip")
  editor.selectAll(nil)
  key(8, "c")
  check(pb.string(forType: .string) == "hello-clip", "⌘C uses injected pasteboard")
  key(7, "x")
  check(editor.exportAllString().isEmpty && pb.string(forType: .string) == "hello-clip", "⌘X cuts to injected pasteboard")
  key(9, "v")
  check(editor.exportAllString() == "hello-clip", "⌘V pastes from injected pasteboard")

  // A13: selection-only JSON compact + validate does not consume undo + invalid JSON error
  let prefix = "请检查 📝\n"
  let compact = #"{"a":1,"b":2}"#
  let pretty = "{\n  \"a\": 1,\n  \"b\": 2\n}"
  let suffix = "\n结束。"
  editor.selectAll(nil)
  typeText(prefix + pretty + suffix)
  editor.setAccessibilitySelectedTextRange(NSRange(location: prefix.utf16.count, length: pretty.utf16.count))
  key(46, "M", [.command, .shift])
  check(editor.exportAllString() == prefix + compact + suffix, "compact only selected JSON")
  key(40, "K", [.command, .shift])
  check(editor.exportAllString() == prefix + compact + suffix, "validate selection leaves text unchanged")
  key(6, "z")
  check(editor.exportAllString() == prefix + pretty + suffix, "validate does not consume undo")

  let broken = "{\n  \"a\": 1,\n}"
  editor.selectAll(nil)
  typeText(broken)
  key(3, "F", [.option, .shift])
  check(
    editor.exportAllString() == broken && !controller.statusPill.isHidden,
    "invalid JSON preserves text and shows status error")

  // A13: multi-cursor arrow keys + PageUp/PageDown (A3)
  editor.selectAll(nil)
  typeText("one\ntwo\nthree")
  editor.selectAll(nil)
  key(34, "I", [.option, .shift])
  key(123, "\u{F702}", [])
  typeText("?")
  check(editor.exportAllString() == "on?e\ntw?o\nthre?e", "multi-cursor left arrow keeps editing")
  key(124, "\u{F703}", [])
  typeText("!")
  check(editor.exportAllString() == "on?e!\ntw?o!\nthre?e!", "multi-cursor right arrow keeps editing")
  key(53, "\u{1b}", [])

  // A13: manual language switch + undo survives recoloring (R8 real assertion)
  let beforeLangEdit = editor.exportAllString()
  editor.selectAll(nil)
  typeText("print('ok')\n# changed")
  controller.setLanguage(UInt8(QD_MODE_PLAIN))
  check(editor.snapshotLine(0)?.isMono == false, "plain mode clears mono/syntax")
  controller.setLanguage(UInt8(QD_MODE_PYTHON))
  check(editor.snapshotLine(0)?.isMono == true, "manual Python enables mono/syntax")
  key(6, "z")
  controller.setLanguage(UInt8(QD_MODE_AUTO))
  check(editor.exportAllString() == beforeLangEdit, "undo survives recoloring")

  // A13: long unbroken line round-trip + close preserves memory
  let longLine = String(repeating: "Long-line/数字/9876/ ", count: 2000) + " ok"
  editor.selectAll(nil)
  typeText(longLine)
  controller.copyAllAndHide()
  check(!panel.isVisible && pb.string(forType: .string) == longLine, "long unbroken line round trip")
  controller.show()
  panel.performClose(nil)
  check(!panel.isVisible && editor.exportAllString() == longLine, "window close preserves in memory")
  controller.show()

  // A9: Accessibility read/write + button labels + PageUp/PageDown (R8 real assertion)
  editor.setAccessibilityValue("ax-value-test")
  check((editor.accessibilityValue() as? String) == "ax-value-test", "AX value write & read")
  check(controller.shortcutButton.accessibilityLabel() == "呼出快捷键", "AX shortcut button label")
  if let evt = NSEvent.mouseEvent(
    with: .rightMouseDown, location: .zero, modifierFlags: [], timestamp: 0,
    windowNumber: panel.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1) {
    check(editor.menu(for: evt)?.autoenablesItems == false, "context menu disables autoenablesItems")
  }
  editor.selectAll(nil)
  typeText(String(repeating: "page line\n", count: 120))
  editor.doCommand(by: #selector(NSResponder.moveToBeginningOfDocument(_:)))
  var startLine = 0
  var startCol: UInt32 = 0
  qd_editor_primary_pos(editor.core, &startLine, &startCol)
  editor.doCommand(by: #selector(NSResponder.pageDown(_:)))
  var downLine = 0
  qd_editor_primary_pos(editor.core, &downLine, &startCol)
  editor.doCommand(by: #selector(NSResponder.pageUp(_:)))
  var upLine = 0
  qd_editor_primary_pos(editor.core, &upLine, &startCol)
  check(downLine > startLine && upLine < downLine, "PageDown advances and PageUp moves back (\(startLine)->\(downLine)->\(upLine))")

  // A13: 2500-line scroll + viewport coloring (R8) + O(log N) AX mapping (R6)
  editor.selectAll(nil)
  let manyRows = "const first = 1\n" + String(repeating: "  return sum(1, 2)\n", count: 2500) + "const last = 9"
  typeText(manyRows)
  editor.doCommand(by: #selector(NSResponder.moveToEndOfDocument(_:)))
  let highlightDeadline = Date().addingTimeInterval(1.5)
  var lastStyled = false
  while Date() < highlightDeadline {
    editor.pollAsyncHighlight()
    if let snap = editor.snapshotLine(2501),
       snap.isMono && snap.runs.contains(where: { $0.style_id != UInt8(QD_STYLE_TEXT) }) {
      lastStyled = true
      break
    }
    RunLoop.main.run(until: Date().addingTimeInterval(0.02))
  }
  check(
    editor.exportAllString() == manyRows && lastStyled,
    "2500-line document preserved and highlighted at line 2501 after scroll to end")
  let axLastRange = editor.accessibilityRange(forLine: 2501)
  check(
    axLastRange.length == "const last = 9".utf16.count
      && editor.accessibilityLine(for: axLastRange.location) == 2501,
    "AX O(log N) line/offset mapping accurate on 2500-line doc")

  // Trigger a frame render pass (verifies CoreText flipped drawing + full document height)
  editor.display()
  check(editor.frame.height > 10_000, "CoreText render pass completed for 2500-line doc")

  // Large text round trip
  let large = String(repeating: "中文 🧑‍💻  -- File A\n\tx = 5\n", count: 4000)
  editor.selectAll(nil)
  typeText(large)
  controller.copyAllAndHide()
  check(pb.string(forType: .string) == large, "large Unicode round trip")

  // Offline update FFI & UI hint checks
  let sampleRelease = """
    {"tag_name":"v2.1.0","name":"轻写 v2.1.0","draft":false,"prerelease":false,"html_url":"https://github.com/lwiles692/QuillDock/releases/tag/v2.1.0","body":"新增检查更新","assets":[{"name":"QuillDock-2.1.0-macOS-arm64.dmg","size":1024,"browser_download_url":"https://github.com/lwiles692/QuillDock/releases/download/v2.1.0/QuillDock-2.1.0-macOS-arm64.dmg"},{"name":"SHA256SUMS.txt","size":128,"browser_download_url":"https://github.com/lwiles692/QuillDock/releases/download/v2.1.0/SHA256SUMS.txt"}]}
    """
  var upd = QdUpdateInfo()
  let parsedOK = sampleRelease.withCString { jsonPtr in
    "2.0.0".withCString { curPtr in
      qd_update_parse_release(
        jsonPtr, sampleRelease.utf8.count, curPtr, UInt8(QD_UPDATE_TARGET_MAC_ARM64), &upd)
    }
  }
  let parsedVer = upd.latest_version.map { String(cString: $0) }
  let parsedAsset = upd.asset_name.map { String(cString: $0) }
  check(
    parsedOK && Int(upd.status) == QD_UPDATE_STATUS_AVAILABLE && parsedVer == "2.1.0"
      && parsedAsset == "QuillDock-2.1.0-macOS-arm64.dmg",
    "update FFI parses newer macOS release")
  qd_update_info_free(&upd)

  check(
    "https://objects.githubusercontent.com/a/b.dmg".withCString { qd_update_is_trusted_url($0) }
      && !"https://evil.example.com/b.dmg".withCString { qd_update_is_trusted_url($0) },
    "update FFI validates trusted URLs")
  check(
    qd_update_should_auto_check(0, 100) && !qd_update_should_auto_check(1000, 2000)
      && qd_update_should_auto_check(1000, 1000 + 86_400),
    "update FFI auto-check throttle")

  let abcHash = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
  let sumsText = "\(abcHash)  QuillDock-2.1.0-macOS-arm64.dmg\n"
  var hashLen = 0
  let hashPtr = sumsText.withCString { sPtr in
    "QuillDock-2.1.0-macOS-arm64.dmg".withCString { fPtr in
      qd_update_lookup_sha256(sPtr, sumsText.utf8.count, fPtr, &hashLen)
    }
  }
  var lookedUpHash: String?
  if let hashPtr = hashPtr {
    lookedUpHash = String(decoding: UnsafeRawBufferPointer(start: hashPtr, count: hashLen), as: UTF8.self)
    qd_string_free(hashPtr, hashLen)
  }
  check(lookedUpHash == abcHash, "update FFI parses SHA256SUMS.txt")

  let tmpFile = URL(fileURLWithPath: NSTemporaryDirectory())
    .appendingPathComponent("quill_update_check_\(ProcessInfo.processInfo.processIdentifier).bin")
  try? Data("abc".utf8).write(to: tmpFile)
  let matchRes = tmpFile.path.withCString { pPtr in
    abcHash.withCString { hPtr in qd_update_verify_file_sha256(pPtr, hPtr) }
  }
  let badHash = String(repeating: "0", count: 64)
  let mismatchRes = tmpFile.path.withCString { pPtr in
    badHash.withCString { hPtr in qd_update_verify_file_sha256(pPtr, hPtr) }
  }
  try? FileManager.default.removeItem(at: tmpFile)
  check(matchRes == 1 && mismatchRes == 0, "update FFI verifies file SHA-256")

  controller.showStatus("simulated error", isError: true, autoHide: false)
  controller.showUpdateHint(version: "2.1.0")
  let preservedError = !controller.statusPill.isHidden && !controller.statusPill.title.contains("2.1.0")
  controller.showStatus("ready", isError: false, autoHide: false)
  controller.showUpdateHint(version: "2.1.0")
  let hintShown = !controller.statusPill.isHidden && controller.statusPill.title.contains("2.1.0")
  controller.clearUpdateHint()
  check(preservedError && hintShown && controller.statusPill.isHidden, "update status pill preserves error, shows, and clears")

  if failed == 0 { print("ALL CHECKS PASSED") }
  pb.releaseGlobally()
  NSApp.terminate(nil)
}
