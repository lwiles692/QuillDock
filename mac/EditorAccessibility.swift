import AppKit

extension EditorView {
  override func isAccessibilityElement() -> Bool { true }
  override func accessibilityRole() -> NSAccessibility.Role? { .textArea }
  override func accessibilityLabel() -> String? { "轻写编辑区" }
  override func accessibilityValue() -> Any? { exportAllString() }

  override func setAccessibilityValue(_ value: Any?) {
    guard let s = value as? String else { return }
    let bytes = Array(s.utf8)
    let dirty = bytes.withUnsafeBufferPointer { buf in
      qd_editor_set_text_utf8(
        core, UnsafeRawPointer(buf.baseAddress)?.assumingMemoryBound(to: CChar.self), buf.count)
    }
    handleDirty(dirty)
  }

  override func accessibilityNumberOfCharacters() -> Int {
    var state = QdImeState()
    qd_editor_ime_state(core, &state)
    return state.virtual_utf16_len
  }

  override func accessibilitySelectedText() -> String? {
    var len = 0
    guard let ptr = qd_editor_copy_selection_utf8(core, &len) else { return "" }
    defer { qd_string_free(ptr, len) }
    return String(decoding: UnsafeRawBufferPointer(start: ptr, count: len), as: UTF8.self)
  }

  override func setAccessibilitySelectedText(_ selectedText: String?) {
    insertText(selectedText ?? "", replacementRange: NSRange(location: NSNotFound, length: 0))
  }

  override func accessibilitySelectedTextRange() -> NSRange {
    selectedRange()
  }

  override func setAccessibilitySelectedTextRange(_ range: NSRange) {
    handleDirty(qd_editor_set_selection_utf16(core, range.location, range.length))
  }

  override func accessibilityVisibleCharacterRange() -> NSRange {
    let totalLines = max(1, Int(qd_editor_line_count(core)))
    let startLine = min(totalLines - 1, max(0, layoutCache.line(atY: max(0, visibleRect.minY - textInset.height))))
    let endLine = min(totalLines - 1, max(startLine, layoutCache.line(atY: max(0, visibleRect.maxY - textInset.height))))
    var startU16 = 0
    var startLen = 0
    var endStartU16 = 0
    var endLenU16 = 0
    guard qd_editor_line_utf16_range(core, startLine, &startU16, &startLen),
          qd_editor_line_utf16_range(core, endLine, &endStartU16, &endLenU16) else {
      return NSRange(location: 0, length: 0)
    }
    let lenU16 = max(0, (endStartU16 + endLenU16) - startU16)
    return NSRange(location: startU16, length: lenU16)
  }

  override func accessibilityString(for range: NSRange) -> String? {
    attributedSubstring(forProposedRange: range, actualRange: nil)?.string
  }

  override func accessibilityLine(for index: Int) -> Int {
    Int(qd_editor_utf16_to_line(core, max(0, index)))
  }

  override func accessibilityRange(forLine line: Int) -> NSRange {
    guard line >= 0 else { return NSRange(location: NSNotFound, length: 0) }
    var startU16 = 0
    var lenU16 = 0
    guard qd_editor_line_utf16_range(core, line, &startU16, &lenU16) else {
      return NSRange(location: NSNotFound, length: 0)
    }
    return NSRange(location: startU16, length: lenU16)
  }

  override func accessibilityFrame(for range: NSRange) -> NSRect {
    let line = accessibilityLine(for: range.location)
    let lineRange = accessibilityRange(forLine: line)
    let col = max(0, range.location - lineRange.location)
    let localRect = caretScreenRectInView(line: line, utf16Col: col)
    let winRect = convert(localRect, to: nil)
    return window?.convertToScreen(winRect) ?? winRect
  }
}
