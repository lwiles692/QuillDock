import AppKit

final class Paper: NSTextView {
  var copyAndHide: (() -> Void)?
  var hideWindow: (() -> Void)?
  var runJSON: ((Int) -> Void)?
  var chooseLanguage: (() -> Void)?
  var scaleText: ((Int) -> Void)?
  // Sorted caret positions while multi-line editing; primary is the blinking one.
  private var cursors: [Int] = []
  private var primary = 0
  private var applyingEdit = false
  private var multi: Bool { cursors.count > 1 }

  override func performKeyEquivalent(with event: NSEvent) -> Bool {
    let flags = event.modifierFlags.intersection([.control, .option, .command, .shift])
    if flags == [.command, .shift] {
      switch event.keyCode {
      case 37: chooseLanguage?()
      case 3: runJSON?(Int(QD_PRETTY))
      case 46: runJSON?(Int(QD_COMPACT))
      case 40: runJSON?(Int(QD_VALIDATE))
      default: return super.performKeyEquivalent(with: event)
      }
      clearCursors()
      return true
    }
    if flags == .command {
      switch event.keyCode {
      case 36, 76:
        if !hasMarkedText() {
          clearCursors()
          copyAndHide?()
        }
        return true
      case 24, 69:
        scaleText?(1)
        return true
      case 27, 78:
        scaleText?(-1)
        return true
      case 29, 82:
        scaleText?(0)
        return true
      default: break
      }
    }
    return super.performKeyEquivalent(with: event)
  }
  override func keyDown(with event: NSEvent) {
    let flags = event.modifierFlags.intersection([.control, .option, .command, .shift])
    if !hasMarkedText() {
      if flags == [.option, .shift], event.keyCode == 34 {  // Option + Shift + I
        if !addLineCursors() { NSSound.beep() }
        return
      }
      if event.keyCode == 48, flags.isEmpty || flags == [.shift] {  // Tab / Shift + Tab
        if multi {
          if flags.isEmpty {
            multiInsert("  ")
          } else {
            clearCursors()
            indent(outdent: true)
          }
        } else {
          indent(outdent: !flags.isEmpty)
        }
        return
      }
    }
    super.keyDown(with: event)
  }
  override func doCommand(by selector: Selector) {
    if !hasMarkedText() {
      if multi {
        switch selector {
        case #selector(insertNewline(_:)):
          multiInsert("\n")
          return
        case #selector(deleteBackward(_:)):
          multiDelete(forward: false)
          return
        case #selector(deleteForward(_:)):
          multiDelete(forward: true)
          return
        case #selector(moveLeft(_:)):
          moveCursors(QD_MOVE_LEFT)
          return
        case #selector(moveRight(_:)):
          moveCursors(QD_MOVE_RIGHT)
          return
        case #selector(moveUp(_:)):
          moveCursors(QD_MOVE_UP)
          return
        case #selector(moveDown(_:)):
          moveCursors(QD_MOVE_DOWN)
          return
        case #selector(moveToBeginningOfLine(_:)), #selector(moveToLeftEndOfLine(_:)):
          moveCursors(QD_MOVE_HOME)
          return
        case #selector(moveToEndOfLine(_:)), #selector(moveToRightEndOfLine(_:)):
          moveCursors(QD_MOVE_END)
          return
        case #selector(insertTab(_:)):
          multiInsert("  ")
          return
        case #selector(insertBacktab(_:)):
          clearCursors()
          indent(outdent: true)
          return
        case #selector(cancelOperation(_:)):
          clearCursors()
          return
        default:
          clearCursors()
        }
      } else if selector == #selector(insertTab(_:)) {
        indent(outdent: false)
        return
      } else if selector == #selector(insertBacktab(_:)) {
        indent(outdent: true)
        return
      }
    }
    super.doCommand(by: selector)
  }
  override func insertText(_ string: Any, replacementRange: NSRange) {
    if multi && !applyingEdit && !hasMarkedText() {
      let value = (string as? String) ?? (string as? NSAttributedString)?.string ?? ""
      multiInsert(value)
      return
    }
    super.insertText(string, replacementRange: replacementRange)
  }
  override func setMarkedText(
    _ string: Any, selectedRange: NSRange, replacementRange: NSRange
  ) {
    clearCursors()
    super.setMarkedText(string, selectedRange: selectedRange, replacementRange: replacementRange)
  }
  override func mouseDown(with event: NSEvent) {
    clearCursors()
    super.mouseDown(with: event)
  }
  override func didChangeText() {
    super.didChangeText()
    if !applyingEdit { clearCursors() }
  }
  override func cancelOperation(_ sender: Any?) {
    if multi {
      clearCursors()
      return
    }
    if hasMarkedText() { super.cancelOperation(sender) } else { hideWindow?() }
  }

  func clearCursors() {
    guard !cursors.isEmpty else { return }
    cursors = []
    primary = 0
    needsDisplay = true
  }

  private func setCursors(_ positions: [Int], primary: Int) {
    guard !positions.isEmpty else {
      clearCursors()
      return
    }
    cursors = positions
    self.primary = min(max(0, primary), positions.count - 1)
    setSelectedRange(NSRange(location: positions[self.primary], length: 0))
    scrollRangeToVisible(selectedRange())
    needsDisplay = true
  }

  // Cursor at the end of every line touched by a multi-line selection.
  @discardableResult
  func addLineCursors() -> Bool {
    let source = Array(string.utf16)
    let selection = selectedRange()
    var found: UnsafeMutablePointer<Int>?
    let count = qd_line_ends(
      source, source.count, selection.location, selection.location + selection.length, &found)
    defer { free(found) }
    guard count > 1, let list = found else { return false }
    setCursors((0..<count).map { list[$0] }, primary: count - 1)
    return true
  }

  private func replace(_ edit: QDEdit) {
    let replacement: String
    if let buffer = edit.text, edit.length > 0 {
      replacement = String(
        decoding: UnsafeBufferPointer(start: buffer, count: edit.length), as: UTF16.self)
    } else {
      replacement = ""
    }
    applyingEdit = true
    breakUndoCoalescing()
    let undo = undoManager
    undo?.beginUndoGrouping()
    super.insertText(
      replacement, replacementRange: NSRange(location: edit.start, length: edit.end - edit.start))
    breakUndoCoalescing()
    undo?.endUndoGrouping()
    applyingEdit = false
  }

  @discardableResult
  func indent(outdent: Bool) -> Bool {
    guard !hasMarkedText() else { return false }
    clearCursors()
    let source = Array(string.utf16)
    let selection = selectedRange()
    var edit = QDEdit()
    defer { qd_edit_free(&edit) }
    guard
      qd_indent(
        source, source.count, selection.location, selection.location + selection.length,
        outdent ? 1 : 0, &edit) != 0
    else { return false }
    replace(edit)
    setSelectedRange(
      NSRange(location: edit.positions[0], length: edit.positions[1] - edit.positions[0]))
    scrollRangeToVisible(selectedRange())
    return true
  }

  private func multiInsert(_ text: String) {
    guard multi else { return }
    let source = Array(string.utf16)
    let insert = Array(text.utf16)
    var edit = QDEdit()
    defer { qd_edit_free(&edit) }
    guard
      qd_multi_insert(
        source, source.count, cursors, cursors.count, insert, insert.count, &edit) != 0
    else { return }
    replace(edit)
    setCursors((0..<edit.count).map { edit.positions[$0] }, primary: primary)
  }

  private func moveCursors(_ direction: Int) {
    guard multi else { return }
    let source = Array(string.utf16)
    var found: UnsafeMutablePointer<Int>?
    let count = qd_move_cursors(
      source, source.count, cursors, cursors.count, Int32(direction), &found)
    defer { free(found) }
    guard count > 0, let list = found else { return }
    setCursors((0..<count).map { list[$0] }, primary: primary)
  }

  private func multiDelete(forward: Bool) {
    guard multi else { return }
    let source = Array(string.utf16)
    var edit = QDEdit()
    defer { qd_edit_free(&edit) }
    guard
      qd_multi_delete(
        source, source.count, cursors, cursors.count, forward ? 1 : 0, &edit) != 0
    else { return }
    replace(edit)
    setCursors((0..<edit.count).map { edit.positions[$0] }, primary: primary)
  }

  private func caretRect(_ position: Int, _ layout: NSLayoutManager, _ container: NSTextContainer)
    -> NSRect
  {
    let origin = textContainerOrigin
    let width: CGFloat = 1.5
    let length = textStorage?.length ?? 0
    if length > 0 {
      if position >= length {
        let extra = layout.extraLineFragmentRect
        if extra.height > 0 {
          return NSRect(
            x: origin.x + extra.minX, y: origin.y + extra.minY, width: width, height: extra.height)
        }
        let glyph = layout.numberOfGlyphs - 1
        let fragment = layout.lineFragmentRect(forGlyphAt: glyph, effectiveRange: nil)
        let bounds = layout.boundingRect(
          forGlyphRange: NSRange(location: glyph, length: 1), in: container)
        return NSRect(
          x: origin.x + bounds.maxX, y: origin.y + fragment.minY, width: width,
          height: fragment.height)
      }
      let glyph = layout.glyphIndexForCharacter(at: position)
      let fragment = layout.lineFragmentRect(forGlyphAt: glyph, effectiveRange: nil)
      let point = layout.location(forGlyphAt: glyph)
      return NSRect(
        x: origin.x + point.x, y: origin.y + fragment.minY, width: width, height: fragment.height)
    }
    let base = font ?? NSFont.systemFont(ofSize: 16)
    return NSRect(
      x: origin.x + container.lineFragmentPadding, y: origin.y, width: width,
      height: base.ascender - base.descender)
  }

  override func draw(_ dirtyRect: NSRect) {
    super.draw(dirtyRect)
    if !cursors.isEmpty, let layout = layoutManager, let container = textContainer {
      NSColor.controlAccentColor.setFill()
      for (index, position) in cursors.enumerated() where index != primary {
        NSBezierPath(rect: caretRect(position, layout, container)).fill()
      }
    }
    if (textStorage?.length ?? 0) == 0 {
      let point = NSPoint(
        x: textContainerInset.width + (textContainer?.lineFragmentPadding ?? 0) + 1,
        y: textContainerInset.height)
      ("输入或粘贴文本…" as NSString).draw(
        at: point,
        withAttributes: [
          .font: font ?? NSFont.systemFont(ofSize: 16),
          .foregroundColor: NSColor.placeholderTextColor,
        ])
    }
  }
}

final class Editor: NSObject, NSTextViewDelegate {
  let window = NSWindow(
    contentRect: NSRect(x: 0, y: 0, width: 660, height: 400),
    styleMask: [.titled, .closable, .resizable, .miniaturizable], backing: .buffered, defer: false)
  let language = NSButton(title: "", target: nil, action: nil)
  let highlight = Highlight()
  let text = Paper(frame: .zero)
  let shortcut = NSButton(title: "", target: nil, action: nil)
  private let action = NSButton(title: "复制并收起  ⌘↩", target: nil, action: nil)
  private let scroll = NSScrollView()
  private var fontSize: CGFloat = 16
  private let surface = NSColor(name: nil) { appearance in
    appearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
      ? NSColor(srgbRed: 0.115, green: 0.118, blue: 0.134, alpha: 1) : NSColor.white
  }
  override init() {
    super.init()
    window.title = "轻写"
    window.isReleasedWhenClosed = false
    window.titlebarAppearsTransparent = true
    window.titlebarSeparatorStyle = .none
    window.backgroundColor = surface
    window.contentMinSize = NSSize(width: 398, height: 172)
    window.level = .floating
    window.collectionBehavior = [.moveToActiveSpace, .fullScreenAuxiliary]
    window.isRestorable = false
    window.center()
    window.setFrameAutosaveName("QuillDockFrame")
    let parent = window.contentView!
    scroll.hasVerticalScroller = true
    scroll.autohidesScrollers = true
    scroll.drawsBackground = false
    scroll.borderType = .noBorder
    text.isRichText = false
    text.allowsUndo = true
    text.importsGraphics = false
    text.usesFindBar = true
    text.drawsBackground = false
    text.textColor = .labelColor
    text.insertionPointColor = .controlAccentColor
    text.isAutomaticQuoteSubstitutionEnabled = false
    text.isAutomaticDashSubstitutionEnabled = false
    text.isAutomaticTextReplacementEnabled = false
    text.isAutomaticSpellingCorrectionEnabled = false
    text.isAutomaticLinkDetectionEnabled = false
    text.isContinuousSpellCheckingEnabled = false
    text.isGrammarCheckingEnabled = false
    text.isAutomaticDataDetectionEnabled = false
    text.isAutomaticTextCompletionEnabled = false
    text.isVerticallyResizable = true
    text.isHorizontallyResizable = false
    text.autoresizingMask = [.width]
    text.textContainerInset = NSSize(width: 17, height: 10)
    text.minSize = .zero
    text.maxSize = NSSize(
      width: CGFloat.greatestFiniteMagnitude, height: CGFloat.greatestFiniteMagnitude)
    text.textContainer?.containerSize = NSSize(width: 620, height: CGFloat.greatestFiniteMagnitude)
    text.textContainer?.widthTracksTextView = true
    let paragraph = NSMutableParagraphStyle()
    paragraph.lineSpacing = 4
    text.defaultParagraphStyle = paragraph
    text.typingAttributes[.paragraphStyle] = paragraph
    text.delegate = self
    text.scaleText = { [weak self] in self?.zoom($0) }
    text.runJSON = { [weak self] in self?.processJSON($0) }
    text.copyAndHide = { [weak self] in self?.copyAll() }
    text.hideWindow = { [weak self] in self?.hide() }
    zoom(0)
    scroll.documentView = text
    setupLanguage(scroll.contentView)
    let line = NSBox()
    line.boxType = .separator
    shortcut.font = .systemFont(ofSize: 12, weight: .medium)
    shortcut.isBordered = false
    shortcut.contentTintColor = .secondaryLabelColor
    shortcut.image = NSImage(systemSymbolName: "keyboard", accessibilityDescription: nil)
    shortcut.imagePosition = .imageLeading
    shortcut.imageHugsTitle = true
    shortcut.toolTip = "更改全局呼出快捷键"
    shortcut.setAccessibilityLabel("呼出快捷键")
    action.target = self
    action.action = #selector(copyAll)
    action.bezelStyle = .rounded
    action.font = .systemFont(ofSize: 13, weight: .medium)
    action.controlSize = .large
    action.toolTip = "复制全文并隐藏窗口"
    updateAction()
    for view in [scroll, line, shortcut, language, action] as [NSView] {
      view.translatesAutoresizingMaskIntoConstraints = false
      parent.addSubview(view)
    }
    NSLayoutConstraint.activate([
      line.leadingAnchor.constraint(equalTo: parent.leadingAnchor),
      line.trailingAnchor.constraint(equalTo: parent.trailingAnchor),
      line.bottomAnchor.constraint(equalTo: parent.bottomAnchor, constant: -53),
      scroll.topAnchor.constraint(equalTo: parent.topAnchor),
      scroll.leadingAnchor.constraint(equalTo: parent.leadingAnchor),
      scroll.trailingAnchor.constraint(equalTo: parent.trailingAnchor),
      scroll.bottomAnchor.constraint(equalTo: line.topAnchor),
      action.trailingAnchor.constraint(equalTo: parent.trailingAnchor, constant: -14),
      action.centerYAnchor.constraint(equalTo: parent.bottomAnchor, constant: -27),
      action.widthAnchor.constraint(greaterThanOrEqualToConstant: 134),
      shortcut.leadingAnchor.constraint(equalTo: parent.leadingAnchor, constant: 20),
      shortcut.centerYAnchor.constraint(equalTo: action.centerYAnchor),
      language.leadingAnchor.constraint(equalTo: shortcut.trailingAnchor, constant: 16),
      language.centerYAnchor.constraint(equalTo: action.centerYAnchor),
      language.trailingAnchor.constraint(lessThanOrEqualTo: action.leadingAnchor, constant: -6),
    ])
    parent.layoutSubtreeIfNeeded()
    text.frame = NSRect(origin: .zero, size: scroll.contentSize)
    window.initialFirstResponder = text
  }
  private func updateAction() {
    let active = (text.textStorage?.length ?? 0) > 0
    if action.isEnabled == active { return }
    action.isEnabled = active
    text.needsDisplay = true
    action.bezelColor = active ? NSColor(srgbRed: 0.29, green: 0.33, blue: 0.84, alpha: 1) : nil
    action.attributedTitle = NSAttributedString(
      string: "复制并收起  ⌘↩",
      attributes: [
        .font: NSFont.systemFont(ofSize: 13, weight: .medium),
        .foregroundColor: active ? NSColor.white : NSColor.secondaryLabelColor,
      ])
  }
  func textDidChange(_ notification: Notification) {
    window.title = "轻写"
    updateAction()
    highlight.schedule()
  }
  func zoom(_ step: Int) {
    fontSize = step == 0 ? 16 : min(32, max(11, fontSize + CGFloat(step)))
    updateFont()
  }
  func updateFont() {
    text.font =
      highlight.mode == QD_PLAIN
      ? .systemFont(ofSize: fontSize)
      : .monospacedSystemFont(ofSize: fontSize - 1, weight: .regular)
    text.needsDisplay = true
  }
  var pasteboard: NSPasteboard = .general
  @objc func copyAll() {
    guard !text.hasMarkedText() else { return }
    let content = text.string
    guard !content.isEmpty else {
      NSSound.beep()
      return
    }
    let pb = pasteboard
    pb.clearContents()
    guard pb.setString(content, forType: .string) else {
      NSSound.beep()
      return
    }
    hide()
  }
  func show() {
    NSApp.activate(ignoringOtherApps: true)
    window.makeKeyAndOrderFront(nil)
    window.makeFirstResponder(text)
  }
  func hide() {
    window.orderOut(nil)
    if NSApp.isActive { NSApp.hide(nil) }
  }
}
