import AppKit

extension Editor {
  func appendJSONActions(to menu: NSMenu) {
    menu.addItem(.separator())
    let commands = [
      ("格式化 JSON", "f", QD_PRETTY), ("压缩 JSON", "m", QD_COMPACT), ("校验 JSON", "k", QD_VALIDATE),
    ]
    for (title, key, tag) in commands {
      let item = menu.addItem(
        withTitle: title, action: #selector(jsonAction(_:)), keyEquivalent: key)
      item.keyEquivalentModifierMask = [.command, .shift]
      item.target = self
      item.tag = Int(tag)
    }
  }

  @objc private func jsonAction(_ item: NSMenuItem) { processJSON(item.tag) }

  func processJSON(_ operation: Int) {
    guard !text.hasMarkedText(), text.selectedRanges.count == 1 else { return }
    text.clearCursors()
    let selection = text.selectedRange()
    let source = text.string as NSString
    let range = selection.length > 0 ? selection : NSRange(location: 0, length: source.length)
    let input = Array(source.substring(with: range).utf16)
    let result = qd_json(input, input.count, Int32(operation), 0)
    defer { qd_json_free(result) }
    let scope = selection.length > 0 ? "选区" : "全文"
    if let error = result.error {
      window.title = "\(scope)第 \(result.line) 行，第 \(result.column) 列 · \(String(cString:error))"
      return
    }
    guard let buffer = result.text else {
      window.title = "\(scope) JSON 校验通过"
      return
    }
    let output = UnsafeBufferPointer(start: buffer, count: result.length)
    if input.elementsEqual(output) {
      window.title = operation == QD_PRETTY ? "\(scope) JSON 已格式化" : "\(scope) JSON 已压缩"
      return
    }
    let replacement = String(decoding: output, as: UTF16.self)
    text.breakUndoCoalescing()
    let undo = text.undoManager
    undo?.beginUndoGrouping()
    text.insertText(replacement, replacementRange: range)
    if selection.length > 0 {
      text.setSelectedRange(NSRange(location: range.location, length: result.length))
    } else {
      text.setSelectedRange(NSRange(location: 0, length: 0))
    }
    text.scrollRangeToVisible(NSRange(location: range.location, length: 0))
    text.breakUndoCoalescing()
    undo?.setActionName(operation == QD_PRETTY ? "格式化 JSON" : "压缩 JSON")
    undo?.endUndoGrouping()
  }
}
