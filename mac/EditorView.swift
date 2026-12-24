import AppKit
import CoreText

final class EditorView: NSView {
  let core: OpaquePointer
  private var coreFreed = false
  var pasteboard: NSPasteboard = .general
  let layoutCache = LayoutCache()
  var theme: EditorTheme = .current(for: nil)
  var fonts: FontMetricsPair = FontMetricsPair(fontSize: 16)

  let textInset = NSSize(width: 20, height: 14)
  private var caretVisible = true
  private var blinkTimer: Timer?
  private var draftTimer: Timer?
  private var isDragging = false
  private var docHeightConstraint: NSLayoutConstraint?

  // Callbacks wired by PanelController
  var onCopyAndHide: (() -> Void)?
  var onHideWindow: (() -> Void)?
  var onOpenLanguage: (() -> Void)?
  var onRunSmartFormat: ((UInt8) -> Void)?
  var onRunJSON: ((UInt8) -> Void)?
  var onOpenFind: ((Bool) -> Void)?
  var onStateChanged: (() -> Void)?

  override var isFlipped: Bool { true }
  override var acceptsFirstResponder: Bool { true }
  override func resetCursorRects() {
    addCursorRect(visibleRect, cursor: .iBeam)
  }

  init(draftPath: String?) {
    // Store nil initially? We need self pointer, so allocate EditorView then initialize core via factory.
    // Wait: we can allocate core using a helper box on the heap so Swift init stays clean.
    self.core = {
      let ptr: OpaquePointer?
      if let path = draftPath {
        ptr = path.withCString { qd_editor_new($0, nil, nil) }
      } else {
        ptr = qd_editor_new(nil, nil, nil)
      }
      return ptr!
    }()
    super.init(frame: NSRect(x: 0, y: 0, width: 640, height: 340))
    wantsLayer = true
    registerForDraggedTypes([.string])
    updateThemeAndFonts()
    rebuildLayout()
    startTimers()
  }

  func releaseCore(cleanExit: Bool) {
    guard !coreFreed else { return }
    coreFreed = true
    stopTimers()
    qd_editor_free(core, cleanExit)
  }

  deinit {
    releaseCore(cleanExit: false)
  }

  // Note: Async highlight polling uses a gentle fallback timer as well as immediate sync parsing
  // for documents <= 200KB, avoiding dangling raw pointers on teardown.
  required init?(coder: NSCoder) { fatalError("unsupported") }

  private var asyncPollTimer: Timer?
  private func startTimers() {
    blinkTimer = Timer.scheduledTimer(withTimeInterval: 0.53, repeats: true) { [weak self] _ in
      guard let self = self, self.window?.firstResponder === self, self.window?.isKeyWindow == true
      else { return }
      self.caretVisible.toggle()
      self.setNeedsDisplay(self.visibleRect)
    }
    draftTimer = Timer.scheduledTimer(withTimeInterval: 0.9, repeats: true) { [weak self] _ in
      guard let self = self else { return }
      qd_editor_tick_draft(self.core, 800)
    }
    asyncPollTimer = Timer.scheduledTimer(withTimeInterval: 0.06, repeats: true) { [weak self] _ in
      self?.pollAsyncHighlight()
    }
  }

  func stopTimers() {
    blinkTimer?.invalidate()
    blinkTimer = nil
    draftTimer?.invalidate()
    draftTimer = nil
    asyncPollTimer?.invalidate()
    asyncPollTimer = nil
  }

  func pollAsyncHighlight() {
    let dirty = qd_editor_poll_async(core)
    if dirty != 0 {
      handleDirty(dirty)
    }
  }

  func resetCaretBlink() {
    caretVisible = true
  }

  func updateThemeAndFonts() {
    theme = EditorTheme.current(for: effectiveAppearance)
    fonts = FontMetricsPair(fontSize: CGFloat(qd_editor_font_size(core)))
    layer?.backgroundColor = theme.background.cgColor
    needsDisplay = true
  }

  override func viewDidChangeEffectiveAppearance() {
    super.viewDidChangeEffectiveAppearance()
    updateThemeAndFonts()
  }

  func currentWrapWidth() -> CGFloat {
    let w = enclosingScrollView?.contentSize.width ?? bounds.width
    return max(80, w - textInset.width * 2)
  }

  func rebuildLayout() {
    layoutCache.reset(
      lineCount: max(1, Int(qd_editor_line_count(core))),
      wrapWidth: currentWrapWidth(),
      defaultLineHeight: fonts.lineHeight)
    syncDocumentHeight()
  }

  func syncDocumentHeight() {
    let minH = enclosingScrollView?.contentSize.height ?? 200
    let targetH = max(minH, layoutCache.totalHeight() + textInset.height * 2 + 24)
    if abs(frame.size.height - targetH) > 0.5 || abs(frame.size.width - (enclosingScrollView?.contentSize.width ?? frame.width)) > 0.5 {
      let targetW = enclosingScrollView?.contentSize.width ?? frame.width
      setFrameSize(NSSize(width: targetW, height: targetH))
    }
  }

  override func resize(withOldSuperviewSize oldSize: NSSize) {
    super.resize(withOldSuperviewSize: oldSize)
    layoutCache.updateWrapWidth(currentWrapWidth())
    syncDocumentHeight()
    needsDisplay = true
  }

  func handleDirty(_ dirty: UInt32) {
    guard dirty != 0 else { return }
    if (dirty & UInt32(QD_DIRTY_FONT)) != 0 {
      updateThemeAndFonts()
      layoutCache.invalidateAll(
        lineCount: max(1, Int(qd_editor_line_count(core))),
        defaultLineHeight: fonts.lineHeight)
      syncDocumentHeight()
    } else if (dirty & UInt32(QD_DIRTY_TEXT | QD_DIRTY_STYLE)) != 0 {
      layoutCache.invalidateAll(
        lineCount: max(1, Int(qd_editor_line_count(core))),
        defaultLineHeight: fonts.lineHeight)
      syncDocumentHeight()
    }
    if (dirty & UInt32(QD_DIRTY_SELECTION | QD_DIRTY_TEXT)) != 0 {
      resetCaretBlink()
      ensurePrimaryCaretVisible()
    }
    needsDisplay = true
    onStateChanged?()
  }

  func ensurePrimaryCaretVisible() {
    var line = 0
    var col: UInt32 = 0
    guard qd_editor_primary_pos(core, &line, &col) else { return }
    let rect = caretScreenRectInView(line: line, utf16Col: Int(col))
    let padded = rect.insetBy(dx: -8, dy: -fonts.lineHeight * 0.5)
    scrollToVisible(padded)
  }

  func snapshotLine(_ lineIndex: Int) -> (text: String, isMono: Bool, runs: [QdStyleRun], selections: [QdUtf16Range], matches: [QdSearchMatch], carets: [(col: Int, primary: Bool, comp: String?, sel: NSRange)])? {
    var raw = QdLineView()
    guard qd_editor_line_snapshot(core, lineIndex, &raw) else { return nil }
    defer { qd_line_view_free(&raw) }

    let text: String
    if let p = raw.text_utf8, raw.text_len > 0 {
      text = String(decoding: UnsafeRawBufferPointer(start: p, count: raw.text_len), as: UTF8.self)
    } else {
      text = ""
    }
    let runs = raw.runs_len > 0 && raw.runs != nil
      ? Array(UnsafeBufferPointer(start: raw.runs, count: raw.runs_len)) : []
    let sels = raw.selections_len > 0 && raw.selections != nil
      ? Array(UnsafeBufferPointer(start: raw.selections, count: raw.selections_len)) : []
    let matches = raw.search_matches_len > 0 && raw.search_matches != nil
      ? Array(UnsafeBufferPointer(start: raw.search_matches, count: raw.search_matches_len)) : []

    var carets: [(Int, Bool, String?, NSRange)] = []
    if raw.carets_len > 0, let cp = raw.carets {
      for i in 0..<raw.carets_len {
        let c = cp[i]
        let comp: String?
        if let sp = c.composition_utf8, c.composition_len > 0 {
          comp = String(decoding: UnsafeRawBufferPointer(start: sp, count: Int(c.composition_len)), as: UTF8.self)
        } else {
          comp = nil
        }
        carets.append((
          Int(c.utf16_col),
          c.is_primary,
          comp,
          NSRange(location: Int(c.comp_sel_start_u16), length: Int(c.comp_sel_len_u16))
        ))
      }
    }
    return (text, raw.is_mono_line, runs, sels, matches, carets)
  }

  func caretScreenRectInView(line: Int, utf16Col: Int) -> NSRect {
    guard let snap = snapshotLine(line) else {
      return NSRect(x: textInset.width, y: textInset.height, width: 2, height: fonts.lineHeight)
    }
    let cached = layoutCache.layout(
      lineIndex: line, text: snap.text, isMonoLine: snap.isMono,
      runs: snap.runs, fonts: fonts, theme: theme)
    let (x, row) = layoutCache.position(cached: cached, utf16Col: utf16Col)
    let y = textInset.height + layoutCache.lineY(line) + CGFloat(row) * fonts.lineHeight
    return NSRect(x: textInset.width + x, y: y, width: 2, height: fonts.lineHeight)
  }

  // MARK: - Vertical multi-cursor movement (soft-wrap aware)
  func moveVertical(delta: Int, extend: Bool) {
    let count = Int(qd_editor_caret_count(core))
    guard count > 0 else { return }
    var carets = [QdCaretPos](repeating: QdCaretPos(), count: count)
    let filled = Int(qd_editor_carets_get(core, &carets, count))
    guard filled > 0 else { return }

    let totalLines = max(1, Int(qd_editor_line_count(core)))
    var targetLines = [Int](repeating: 0, count: filled)
    var targetCols = [UInt32](repeating: 0, count: filled)
    var stickyXs = [Double](repeating: 0, count: filled)

    for i in 0..<filled {
      let c = carets[i]
      guard let snap = snapshotLine(c.line) else { continue }
      let cached = layoutCache.layout(
        lineIndex: c.line, text: snap.text, isMonoLine: snap.isMono,
        runs: snap.runs, fonts: fonts, theme: theme)
      let (curX, curRow) = layoutCache.position(cached: cached, utf16Col: Int(c.utf16_col))
      let sticky = c.has_sticky_x ? CGFloat(c.sticky_x) : curX
      stickyXs[i] = Double(sticky)

      let nextRow = curRow + delta
      if nextRow >= 0 && nextRow < cached.wrapped.count {
        targetLines[i] = c.line
        let col = layoutCache.hitTest(
          cached: cached, localX: sticky,
          localY: CGFloat(nextRow) * fonts.lineHeight + 1,
          lineHeight: fonts.lineHeight)
        targetCols[i] = UInt32(col)
      } else {
        let adjLine = c.line + (delta < 0 ? -1 : 1)
        if adjLine < 0 {
          targetLines[i] = 0
          targetCols[i] = 0
        } else if adjLine >= totalLines {
          targetLines[i] = totalLines - 1
          if let lastSnap = snapshotLine(totalLines - 1) {
            targetCols[i] = UInt32(lastSnap.text.utf16.count)
          }
        } else {
          targetLines[i] = adjLine
          if let adjSnap = snapshotLine(adjLine) {
            let adjCached = layoutCache.layout(
              lineIndex: adjLine, text: adjSnap.text, isMonoLine: adjSnap.isMono,
              runs: adjSnap.runs, fonts: fonts, theme: theme)
            let rowInAdj = delta < 0 ? max(0, adjCached.wrapped.count - 1) : 0
            let col = layoutCache.hitTest(
              cached: adjCached, localX: sticky,
              localY: CGFloat(rowInAdj) * fonts.lineHeight + 1,
              lineHeight: fonts.lineHeight)
            targetCols[i] = UInt32(col)
          }
        }
      }
    }

    let dirty = qd_editor_apply_vertical_targets(
      core, targetLines, targetCols, stickyXs, filled, extend)
    handleDirty(dirty)
  }

  // MARK: - Drawing
  override func draw(_ dirtyRect: NSRect) {
    guard let ctx = NSGraphicsContext.current?.cgContext else { return }
    theme.background.setFill()
    dirtyRect.fill()

    layoutCache.updateWrapWidth(currentWrapWidth())

    if qd_editor_is_empty(core) {
      let placeholder = "输入或粘贴文本…" as NSString
      placeholder.draw(
        at: NSPoint(x: textInset.width + 2, y: textInset.height + (fonts.lineHeight - (fonts.prose.ascender - fonts.prose.descender)) * 0.5),
        withAttributes: [
          .font: fonts.prose,
          .foregroundColor: theme.placeholder,
        ])
      if caretVisible && window?.firstResponder === self && window?.isKeyWindow == true {
        theme.accent.setFill()
        NSRect(x: textInset.width, y: textInset.height + 2, width: 2, height: fonts.lineHeight - 4).fill()
      }
      return
    }

    let totalLines = max(1, Int(qd_editor_line_count(core)))
    let minY = max(0, dirtyRect.minY - textInset.height - fonts.lineHeight)
    let maxY = max(0, dirtyRect.maxY - textInset.height + fonts.lineHeight)
    let startLine = layoutCache.line(atY: minY)
    let endLine = min(totalLines - 1, layoutCache.line(atY: maxY) + 1)

    let drawCarets = caretVisible && window?.firstResponder === self && window?.isKeyWindow == true

    guard startLine <= endLine else { return }
    for lineIdx in startLine...endLine {
      guard let snap = snapshotLine(lineIdx) else { continue }
      let cached = layoutCache.layout(
        lineIndex: lineIdx, text: snap.text, isMonoLine: snap.isMono,
        runs: snap.runs, fonts: fonts, theme: theme)
      let topY = textInset.height + layoutCache.lineY(lineIdx)

      // 1. Inline code pill backgrounds
      for run in snap.runs where (run.flags & UInt8(QD_RUN_INLINE_CODE_BG)) != 0 {
        theme.inlineCodeBg.setFill()
        for r in layoutCache.rects(
          cached: cached, startCol: Int(run.start_utf16), lenCol: Int(run.len_utf16),
          lineHeight: fonts.lineHeight, topY: topY, originX: textInset.width)
        {
          let pill = NSBezierPath(roundedRect: r.insetBy(dx: -1, dy: 2), xRadius: 4, yRadius: 4)
          pill.fill()
        }
      }

      // 2. Search match highlights
      for m in snap.matches {
        (m.is_active ? theme.searchActiveBg : theme.searchMatchBg).setFill()
        for r in layoutCache.rects(
          cached: cached, startCol: Int(m.range.start), lenCol: Int(m.range.len),
          lineHeight: fonts.lineHeight, topY: topY, originX: textInset.width)
        {
          NSBezierPath(roundedRect: r.insetBy(dx: 0, dy: 1), xRadius: 3, yRadius: 3).fill()
        }
      }

      // 3. Selection highlights
      for sel in snap.selections {
        theme.selectionBg.setFill()
        for r in layoutCache.rects(
          cached: cached, startCol: Int(sel.start), lenCol: Int(sel.len),
          lineHeight: fonts.lineHeight, topY: topY, originX: textInset.width)
        {
          NSBezierPath(roundedRect: r, xRadius: 2, yRadius: 2).fill()
        }
      }

      // 4. Text via CoreText (flipped coordinate transform!)
      ctx.saveGState()
      ctx.textMatrix = CGAffineTransform(scaleX: 1, y: -1)
      for (row, wline) in cached.wrapped.enumerated() {
        let baselineY = topY + CGFloat(row) * fonts.lineHeight + fonts.ascent
        ctx.textPosition = CGPoint(x: textInset.width, y: baselineY)
        CTLineDraw(wline.ctLine, ctx)
      }
      ctx.restoreGState()

      // 5. Error underline squiggles
      for run in snap.runs where (run.flags & UInt8(QD_RUN_ERROR_SQUIGGLE)) != 0 {
        theme.errorUnderline.setStroke()
        for r in layoutCache.rects(
          cached: cached, startCol: Int(run.start_utf16), lenCol: Int(run.len_utf16),
          lineHeight: fonts.lineHeight, topY: topY, originX: textInset.width)
        {
          let path = NSBezierPath()
          path.lineWidth = 1.5
          let y = r.maxY - 2
          var x = r.minX
          var up = true
          path.move(to: NSPoint(x: x, y: y))
          while x < r.maxX {
            x = min(r.maxX, x + 3)
            path.line(to: NSPoint(x: x, y: up ? y - 2.5 : y))
            up.toggle()
          }
          path.stroke()
        }
      }

      // 6. Carets & mirrored multi-cursor IME preedit overlays
      for caret in snap.carets {
        let (cx, row) = layoutCache.position(cached: cached, utf16Col: caret.col)
        let caretX = textInset.width + cx
        let rowY = topY + CGFloat(row) * fonts.lineHeight
        let barW: CGFloat = caret.primary ? 2.0 : 1.5
        var caretDrawX = caretX
        var showCaret = true

        if let comp = caret.comp, !comp.isEmpty {
          let attr = NSAttributedString(
            string: comp,
            attributes: [
              .font: snap.isMono ? fonts.mono : fonts.prose,
              .foregroundColor: theme.foreground,
              .underlineStyle: NSUnderlineStyle.single.rawValue,
              .underlineColor: theme.accent,
            ])
          let size = attr.size()
          let compUtf16Len = comp.utf16.count
          let selStart = max(0, min(caret.sel.location, compUtf16Len))
          let selEnd = max(selStart, min(caret.sel.location + caret.sel.length, compUtf16Len))
          let compLine = CTLineCreateWithAttributedString(attr)
          let selStartX = CTLineGetOffsetForStringIndex(compLine, selStart, nil)

          let bgRect = NSRect(x: caretX, y: rowY + 1, width: size.width + barW + 2, height: fonts.lineHeight - 2)
          theme.background.withAlphaComponent(0.95).setFill()
          bgRect.fill()

          if selEnd > selStart {
            let selEndX = CTLineGetOffsetForStringIndex(compLine, selEnd, nil)
            theme.selectionBg.setFill()
            NSRect(
              x: caretX + 1 + selStartX,
              y: rowY + 1,
              width: max(2, selEndX - selStartX),
              height: fonts.lineHeight - 2
            ).fill()
            showCaret = false
          } else {
            caretDrawX = caretX + 1 + selStartX
          }

          attr.draw(at: NSPoint(x: caretX + 1, y: rowY + (fonts.lineHeight - size.height) * 0.5))
        }

        if drawCarets && showCaret {
          theme.accent.setFill()
          NSRect(x: caretDrawX, y: rowY + 2, width: barW, height: fonts.lineHeight - 4).fill()
        }
      }
    }
    syncDocumentHeight()
  }

  // MARK: - Pointer interaction
  private func hitTestPoint(_ windowPoint: NSPoint) -> (Int, Int) {
    let local = convert(windowPoint, from: nil)
    let y = max(0, local.y - textInset.height)
    let x = max(0, local.x - textInset.width)
    let lineIdx = layoutCache.line(atY: y)
    guard let snap = snapshotLine(lineIdx) else { return (lineIdx, 0) }
    let cached = layoutCache.layout(
      lineIndex: lineIdx, text: snap.text, isMonoLine: snap.isMono,
      runs: snap.runs, fonts: fonts, theme: theme)
    let localY = max(0, y - layoutCache.lineY(lineIdx))
    let col = layoutCache.hitTest(cached: cached, localX: x, localY: localY, lineHeight: fonts.lineHeight)
    return (lineIdx, col)
  }

  override func mouseDown(with event: NSEvent) {
    window?.makeFirstResponder(self)
    let (line, col) = hitTestPoint(event.locationInWindow)
    if event.clickCount == 3 {
      handleDirty(qd_editor_select_line_at(core, line))
      isDragging = false
      return
    }
    if event.clickCount == 2 {
      handleDirty(qd_editor_select_word_at(core, line, UInt32(col)))
      isDragging = false
      return
    }
    let extend = event.modifierFlags.contains(.shift)
    let add = event.modifierFlags.contains(.option)
    handleDirty(qd_editor_set_cursor(core, line, UInt32(col), extend, add))
    isDragging = true
  }

  override func mouseDragged(with event: NSEvent) {
    guard isDragging else { return }
    let (line, col) = hitTestPoint(event.locationInWindow)
    handleDirty(qd_editor_set_cursor(core, line, UInt32(col), true, false))
  }

  override func mouseUp(with event: NSEvent) {
    isDragging = false
  }

  // MARK: - Keyboard shortcuts & standard Edit menu actions
  override func performKeyEquivalent(with event: NSEvent) -> Bool {
    guard window?.firstResponder === self else {
      return super.performKeyEquivalent(with: event)
    }
    let flags = event.modifierFlags.intersection([.control, .option, .command, .shift])
    if flags == [.command, .shift] {
      switch event.keyCode {
      case 37: onOpenLanguage?()                // ⌘⇧L
      case 46: onRunSmartFormat?(UInt8(QD_JSON_COMPACT)) // ⌘⇧M (SQL or JSON)
      case 40: onRunJSON?(UInt8(QD_JSON_VALIDATE))       // ⌘⇧K
      case 6: handleDirty(qd_editor_command(core, UInt32(QD_CMD_REDO))) // ⌘⇧Z
      default: return super.performKeyEquivalent(with: event)
      }
      return true
    }
    if flags == [.command, .option] && event.keyCode == 3 { // ⌥⌘F Replace
      onOpenFind?(true)
      return true
    }
    if flags == .command {
      switch event.keyCode {
      case 36, 76: // ⌘Enter
        if !hasMarkedText() { onCopyAndHide?() }
        return true
      case 3: onOpenFind?(false); return true   // ⌘F
      case 2: handleDirty(qd_editor_command(core, UInt32(QD_CMD_ADD_NEXT_OCCURRENCE))); return true // ⌘D
      case 24, 69: handleDirty(qd_editor_command(core, UInt32(QD_CMD_ZOOM_IN))); return true
      case 27, 78: handleDirty(qd_editor_command(core, UInt32(QD_CMD_ZOOM_OUT))); return true
      case 29, 82: handleDirty(qd_editor_command(core, UInt32(QD_CMD_ZOOM_RESET))); return true
      case 0: selectAll(nil); return true
      case 6: undo(nil); return true
      case 7: cut(nil); return true
      case 8: copy(nil); return true
      case 9: paste(nil); return true
      default: break
      }
    }
    return super.performKeyEquivalent(with: event)
  }

  override func keyDown(with event: NSEvent) {
    let flags = event.modifierFlags.intersection([.control, .option, .command, .shift])
    if !hasMarkedText() {
      if flags == [.option, .shift] && event.keyCode == 34 { // ⌥⇧I
        let dirty = qd_editor_command(core, UInt32(QD_CMD_ADD_LINE_CURSORS))
        if dirty == 0 { NSSound.beep() } else { handleDirty(dirty) }
        return
      }
      if flags == [.option, .shift] && event.keyCode == 3 { // ⇧⌥F (VS Code format)
        onRunSmartFormat?(UInt8(QD_JSON_PRETTY))
        return
      }
      if event.keyCode == 48 && (flags.isEmpty || flags == .shift) {
        let cmd = flags.isEmpty ? QD_CMD_INDENT : QD_CMD_OUTDENT
        handleDirty(qd_editor_command(core, UInt32(cmd)))
        return
      }
      if event.keyCode == 53 { // Esc
        cancelOperation(nil)
        return
      }
    }
    interpretKeyEvents([event])
  }

  override func cancelOperation(_ sender: Any?) {
    if hasMarkedText() {
      handleDirty(qd_editor_ime_cancel(core))
      return
    }
    if qd_editor_caret_count(core) > 1 {
      handleDirty(qd_editor_command(core, UInt32(QD_CMD_COLLAPSE_CURSORS)))
      return
    }
    onHideWindow?()
  }

  @objc func undo(_ sender: Any?) { handleDirty(qd_editor_command(core, UInt32(QD_CMD_UNDO))) }
  @objc func redo(_ sender: Any?) { handleDirty(qd_editor_command(core, UInt32(QD_CMD_REDO))) }
  @objc override func selectAll(_ sender: Any?) {
    handleDirty(qd_editor_command(core, UInt32(QD_CMD_SELECT_ALL)))
  }

  @objc func copy(_ sender: Any?) {
    var len = 0
    guard let ptr = qd_editor_copy_selection_utf8(core, &len) else { return }
    defer { qd_string_free(ptr, len) }
    guard len > 0 else { return }
    let s = String(decoding: UnsafeRawBufferPointer(start: ptr, count: len), as: UTF8.self)
    pasteboard.clearContents()
    pasteboard.setString(s, forType: .string)
  }

  @objc func cut(_ sender: Any?) {
    var len = 0
    var dirty: UInt32 = 0
    guard let ptr = qd_editor_cut_utf8(core, &dirty, &len) else { return }
    defer { qd_string_free(ptr, len) }
    if len > 0 {
      let s = String(decoding: UnsafeRawBufferPointer(start: ptr, count: len), as: UTF8.self)
      pasteboard.clearContents()
      pasteboard.setString(s, forType: .string)
    }
    handleDirty(dirty)
  }

  @objc func paste(_ sender: Any?) {
    guard let s = pasteboard.string(forType: .string), !s.isEmpty else { return }
    let bytes = Array(s.utf8)
    let dirty = bytes.withUnsafeBufferPointer { buf in
      qd_editor_paste_utf8(core, UnsafeRawPointer(buf.baseAddress)?.assumingMemoryBound(to: CChar.self), buf.count)
    }
    handleDirty(dirty)
  }

  // MARK: - Context Menu & Drag-and-Drop (A11)
  override func menu(for event: NSEvent) -> NSMenu? {
    let menu = NSMenu()
    menu.autoenablesItems = false
    let hasSel = qd_editor_has_selection(core)
    let cutItem = menu.addItem(withTitle: "剪切", action: #selector(cut(_:)), keyEquivalent: "")
    cutItem.target = self
    cutItem.isEnabled = hasSel
    let copyItem = menu.addItem(withTitle: "复制", action: #selector(copy(_:)), keyEquivalent: "")
    copyItem.target = self
    copyItem.isEnabled = hasSel
    let pasteItem = menu.addItem(withTitle: "粘贴", action: #selector(paste(_:)), keyEquivalent: "")
    pasteItem.target = self
    pasteItem.isEnabled = (pasteboard.string(forType: .string)?.isEmpty == false)
    menu.addItem(.separator())
    let selAllItem = menu.addItem(withTitle: "全选", action: #selector(selectAll(_:)), keyEquivalent: "")
    selAllItem.target = self
    menu.addItem(.separator())
    let findItem = menu.addItem(withTitle: "查找…", action: #selector(openFindFromContext), keyEquivalent: "")
    findItem.target = self
    return menu
  }

  @objc private func openFindFromContext() { onOpenFind?(false) }

  override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation {
    sender.draggingPasteboard.canReadObject(forClasses: [NSString.self], options: nil) ? .copy : []
  }

  override func draggingUpdated(_ sender: NSDraggingInfo) -> NSDragOperation {
    sender.draggingPasteboard.canReadObject(forClasses: [NSString.self], options: nil) ? .copy : []
  }

  override func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
    guard let dropped = sender.draggingPasteboard.string(forType: .string), !dropped.isEmpty else {
      return false
    }
    let (line, col) = hitTestPoint(sender.draggingLocation)
    handleDirty(qd_editor_set_cursor(core, line, UInt32(col), false, false))
    let bytes = Array(dropped.utf8)
    let dirty = bytes.withUnsafeBufferPointer { buf in
      qd_editor_paste_utf8(core, UnsafeRawPointer(buf.baseAddress)?.assumingMemoryBound(to: CChar.self), buf.count)
    }
    handleDirty(dirty)
    window?.makeFirstResponder(self)
    return true
  }

  func exportAllString() -> String {
    var len = 0
    guard let ptr = qd_editor_export_utf8(core, false, &len) else { return "" }
    defer { qd_string_free(ptr, len) }
    return String(decoding: UnsafeRawBufferPointer(start: ptr, count: len), as: UTF8.self)
  }
}
