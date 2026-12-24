import AppKit

extension EditorView: NSTextInputClient {
  func insertText(_ string: Any, replacementRange: NSRange) {
    let text = (string as? String) ?? (string as? NSAttributedString)?.string ?? ""
    guard !text.isEmpty else {
      handleDirty(qd_editor_ime_cancel(core))
      return
    }
    let units = Array(text.utf16)
    let dirty = units.withUnsafeBufferPointer { buf in
      qd_editor_ime_commit_utf16(core, buf.baseAddress, buf.count)
    }
    handleDirty(dirty)
  }

  func setMarkedText(_ string: Any, selectedRange: NSRange, replacementRange: NSRange) {
    let text = (string as? String) ?? (string as? NSAttributedString)?.string ?? ""
    let units = Array(text.utf16)
    let dirty = units.withUnsafeBufferPointer { buf in
      qd_editor_ime_set_marked_utf16(
        core, buf.baseAddress, buf.count,
        selectedRange.location == NSNotFound ? units.count : selectedRange.location,
        selectedRange.length)
    }
    handleDirty(dirty)
  }

  func unmarkText() {
    handleDirty(qd_editor_ime_cancel(core))
  }

  func selectedRange() -> NSRange {
    guard !coreFreed else { return NSRange(location: 0, length: 0) }
    var state = QdImeState()
    qd_editor_ime_state(core, &state)
    return NSRange(location: state.sel_start_u16, length: state.sel_len_u16)
  }

  func markedRange() -> NSRange {
    guard !coreFreed else { return NSRange(location: NSNotFound, length: 0) }
    var state = QdImeState()
    qd_editor_ime_state(core, &state)
    if state.has_marked {
      return NSRange(location: state.marked_start_u16, length: state.marked_len_u16)
    }
    return NSRange(location: NSNotFound, length: 0)
  }

  func hasMarkedText() -> Bool {
    guard !coreFreed else { return false }
    var state = QdImeState()
    qd_editor_ime_state(core, &state)
    return state.is_composing
  }

  func attributedSubstring(forProposedRange range: NSRange, actualRange: NSRangePointer?) -> NSAttributedString? {
    var state = QdImeState()
    qd_editor_ime_state(core, &state)
    let start = min(range.location, state.virtual_utf16_len)
    let end = min(range.location + range.length, state.virtual_utf16_len)
    actualRange?.pointee = NSRange(location: start, length: end - start)
    guard end > start else { return NSAttributedString(string: "") }
    var len = 0
    guard let ptr = qd_editor_virtual_utf16_slice_utf8(core, start, end, &len) else { return nil }
    defer { qd_string_free(ptr, len) }
    let s = String(decoding: UnsafeRawBufferPointer(start: ptr, count: len), as: UTF8.self)
    return NSAttributedString(string: s)
  }

  func validAttributesForMarkedText() -> [NSAttributedString.Key] {
    [.underlineStyle, .underlineColor, .foregroundColor, .backgroundColor]
  }

  func firstRect(forCharacterRange range: NSRange, actualRange: NSRangePointer?) -> NSRect {
    var line = 0
    var col: UInt32 = 0
    qd_editor_primary_pos(core, &line, &col)
    let localRect = caretScreenRectInView(line: line, utf16Col: Int(col))
    let windowRect = convert(localRect, to: nil)
    return window?.convertToScreen(windowRect) ?? windowRect
  }

  func characterIndex(for point: NSPoint) -> Int {
    guard let win = window else { return NSNotFound }
    let winPt = win.convertPoint(fromScreen: point)
    let local = convert(winPt, from: nil)
    let line = layoutCache.line(atY: max(0, local.y - textInset.height))
    guard let cached = ensureLineLayout(line) else { return 0 }
    return layoutCache.hitTest(
      cached: cached, localX: max(0, local.x - textInset.width),
      localY: max(0, local.y - textInset.height - layoutCache.lineY(line)),
      lineHeight: fonts.lineHeight)
  }

  override func doCommand(by selector: Selector) {
    let cmd: UInt32?
    switch selector {
    case #selector(insertNewline(_:)), #selector(insertNewlineIgnoringFieldEditor(_:)):
      cmd = UInt32(QD_CMD_NEWLINE)
    case #selector(deleteBackward(_:)):
      cmd = UInt32(QD_CMD_BACKSPACE)
    case #selector(deleteForward(_:)):
      cmd = UInt32(QD_CMD_DELETE_FORWARD)
    case #selector(deleteWordBackward(_:)):
      cmd = UInt32(QD_CMD_DELETE_WORD_BACKWARD)
    case #selector(deleteWordForward(_:)):
      cmd = UInt32(QD_CMD_DELETE_WORD_FORWARD)
    case #selector(deleteToEndOfLine(_:)):
      cmd = UInt32(QD_CMD_DELETE_TO_LINE_END)
    case #selector(insertTab(_:)):
      cmd = UInt32(QD_CMD_INDENT)
    case #selector(insertBacktab(_:)):
      cmd = UInt32(QD_CMD_OUTDENT)
    case #selector(moveLeft(_:)):
      cmd = UInt32(QD_CMD_MOVE_LEFT)
    case #selector(moveRight(_:)):
      cmd = UInt32(QD_CMD_MOVE_RIGHT)
    case #selector(moveLeftAndModifySelection(_:)):
      cmd = UInt32(QD_CMD_MOVE_LEFT_EXTEND)
    case #selector(moveRightAndModifySelection(_:)):
      cmd = UInt32(QD_CMD_MOVE_RIGHT_EXTEND)
    case #selector(moveWordLeft(_:)):
      cmd = UInt32(QD_CMD_MOVE_WORD_LEFT)
    case #selector(moveWordRight(_:)):
      cmd = UInt32(QD_CMD_MOVE_WORD_RIGHT)
    case #selector(moveWordLeftAndModifySelection(_:)):
      cmd = UInt32(QD_CMD_MOVE_WORD_LEFT_EXTEND)
    case #selector(moveWordRightAndModifySelection(_:)):
      cmd = UInt32(QD_CMD_MOVE_WORD_RIGHT_EXTEND)
    case #selector(moveToBeginningOfLine(_:)), #selector(moveToLeftEndOfLine(_:)),
      #selector(moveToBeginningOfParagraph(_:)):
      cmd = UInt32(QD_CMD_MOVE_LINE_HOME)
    case #selector(moveToEndOfLine(_:)), #selector(moveToRightEndOfLine(_:)),
      #selector(moveToEndOfParagraph(_:)):
      cmd = UInt32(QD_CMD_MOVE_LINE_END)
    case #selector(moveToBeginningOfLineAndModifySelection(_:)),
      #selector(moveToLeftEndOfLineAndModifySelection(_:)):
      cmd = UInt32(QD_CMD_MOVE_LINE_HOME_EXTEND)
    case #selector(moveToEndOfLineAndModifySelection(_:)),
      #selector(moveToRightEndOfLineAndModifySelection(_:)):
      cmd = UInt32(QD_CMD_MOVE_LINE_END_EXTEND)
    case #selector(moveToBeginningOfDocument(_:)):
      cmd = UInt32(QD_CMD_MOVE_DOC_START)
    case #selector(moveToEndOfDocument(_:)):
      cmd = UInt32(QD_CMD_MOVE_DOC_END)
    case #selector(moveToBeginningOfDocumentAndModifySelection(_:)):
      cmd = UInt32(QD_CMD_MOVE_DOC_START_EXTEND)
    case #selector(moveToEndOfDocumentAndModifySelection(_:)):
      cmd = UInt32(QD_CMD_MOVE_DOC_END_EXTEND)
    case #selector(moveUp(_:)):
      moveVertical(delta: -1, extend: false)
      return
    case #selector(moveDown(_:)):
      moveVertical(delta: 1, extend: false)
      return
    case #selector(moveUpAndModifySelection(_:)):
      moveVertical(delta: -1, extend: true)
      return
    case #selector(moveDownAndModifySelection(_:)):
      moveVertical(delta: 1, extend: true)
      return
    case #selector(pageUp(_:)), #selector(scrollPageUp(_:)):
      let rows = max(1, Int(floor(visibleRect.height / max(1, fonts.lineHeight))) - 1)
      moveVertical(delta: -rows, extend: false)
      return
    case #selector(pageDown(_:)), #selector(scrollPageDown(_:)):
      let rows = max(1, Int(floor(visibleRect.height / max(1, fonts.lineHeight))) - 1)
      moveVertical(delta: rows, extend: false)
      return
    case #selector(pageUpAndModifySelection(_:)):
      let rows = max(1, Int(floor(visibleRect.height / max(1, fonts.lineHeight))) - 1)
      moveVertical(delta: -rows, extend: true)
      return
    case #selector(pageDownAndModifySelection(_:)):
      let rows = max(1, Int(floor(visibleRect.height / max(1, fonts.lineHeight))) - 1)
      moveVertical(delta: rows, extend: true)
      return
    case #selector(selectAll(_:)):
      cmd = UInt32(QD_CMD_SELECT_ALL)
    case #selector(cancelOperation(_:)):
      cancelOperation(nil)
      return
    default:
      cmd = nil
    }
    if let c = cmd {
      handleDirty(qd_editor_command(core, c))
    } else {
      super.doCommand(by: selector)
    }
  }
}
