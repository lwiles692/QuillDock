import AppKit

/// The backing store and undo stack are plain text. Color is a transient layout attribute.
final class Highlight: NSObject {
  private weak var view: NSTextView?
  private var refresh: DispatchWorkItem?
  private var styles = [UInt8]()
  private var covered = NSRange()
  private var drawing = false
  private(set) var mode = Int(QD_AUTO)
  private static let palette = (0..<Int(QD_STYLES)).map { code in
    NSColor(name: nil) { appearance in
      let dark = appearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
      let rgb = qd_rgb(Int32(code), dark ? 1 : 0)
      return NSColor(
        srgbRed: CGFloat(rgb >> 16) / 255, green: CGFloat(rgb >> 8 & 255) / 255,
        blue: CGFloat(rgb & 255) / 255, alpha: 1)
    }
  }
  func attach(_ text: NSTextView, _ clip: NSClipView) {
    view = text
    _ = text.layoutManager
    clip.postsBoundsChangedNotifications = true
    clip.postsFrameChangedNotifications = true
    for change in [NSView.boundsDidChangeNotification, NSView.frameDidChangeNotification] {
      NotificationCenter.default.addObserver(
        self, selector: #selector(moved), name: change, object: clip)
    }
  }
  func changeMode(_ value: Int) {
    mode = value
    render()
  }
  func schedule() {
    refresh?.cancel()
    let work = DispatchWorkItem { [weak self] in self?.render() }
    refresh = work
    DispatchQueue.main.asyncAfter(deadline: .now() + 0.045, execute: work)
  }
  func render() {
    refresh?.cancel()
    refresh = nil
    guard let text = view, !text.hasMarkedText(), let layout = text.layoutManager else { return }
    let length = text.textStorage?.length ?? 0
    drawing = true
    covered = NSRange()
    if length > 0 {
      layout.removeTemporaryAttribute(
        .foregroundColor, forCharacterRange: NSRange(location: 0, length: length))
    }
    styles.removeAll(keepingCapacity: false)
    if length > 0 && mode != QD_PLAIN {
      let input = Array(text.string.utf16)
      styles = [UInt8](repeating: 0, count: input.count)
      qd_highlight(input, input.count, &styles, Int32(mode))
    }
    drawing = false
    moved()
  }

  // Keep TextKit work bounded by the viewport, even for thousands of lines.
  @objc private func moved() {
    guard !drawing, refresh == nil, !styles.isEmpty, let text = view, !text.hasMarkedText(),
      styles.count == text.textStorage?.length, let layout = text.layoutManager,
      let container = text.textContainer
    else { return }
    drawing = true
    defer { drawing = false }
    let visible = text.visibleRect.offsetBy(
      dx: -text.textContainerOrigin.x, dy: -text.textContainerOrigin.y)
    let glyphs = layout.glyphRange(forBoundingRect: visible, in: container)
    let chars = layout.characterRange(forGlyphRange: glyphs, actualGlyphRange: nil)
    if covered.length > 0 && NSLocationInRange(chars.location, covered)
      && NSMaxRange(chars) <= NSMaxRange(covered)
    {
      return
    }
    let first = max(0, chars.location - 1600)
    let end = min(styles.count, NSMaxRange(chars) + 1600)
    guard first < end else { return }
    if covered.length > 0 {
      layout.removeTemporaryAttribute(.foregroundColor, forCharacterRange: covered)
    }
    covered = NSRange(location: first, length: end - first)
    var i = first
    while i < end {
      let style = styles[i]
      let start = i
      i += 1
      while i < end && styles[i] == style { i += 1 }
      if style != 0 {
        layout.addTemporaryAttribute(
          .foregroundColor, value: Self.palette[Int(style)],
          forCharacterRange: NSRange(location: start, length: i - start))
      }
    }
  }
}

extension Editor {
  private func languageName(_ index: Int) -> String {
    if index == QD_AUTO { return "自动" }
    if index == QD_PLAIN { return "纯文本" }
    return String(cString: qd_name(Int32(index)))
  }
  func setupLanguage(_ clip: NSClipView) {
    highlight.attach(text, clip)
    language.font = .systemFont(ofSize: 12, weight: .medium)
    language.isBordered = false
    language.contentTintColor = .secondaryLabelColor
    language.image = NSImage(
      systemSymbolName: "chevron.left.forwardslash.chevron.right", accessibilityDescription: nil)
    language.imagePosition = .imageLeading
    language.imageHugsTitle = true
    language.target = self
    language.action = #selector(openLanguage)
    language.toolTip = "代码高亮和 JSON 工具（⌘⇧L）"
    language.setAccessibilityLabel("代码高亮")
    language.title = " 自动  ⌄"
    text.chooseLanguage = { [weak self] in self?.openLanguage() }
  }
  @objc func openLanguage() {
    guard !text.hasMarkedText() else { return }
    let menu = NSMenu()
    for mode in 0..<Int(QD_MODES) {
      if mode == QD_WEB { menu.addItem(.separator()) }
      let item = menu.addItem(
        withTitle: languageName(mode), action: #selector(languagePicked(_:)), keyEquivalent: "")
      item.tag = mode
      item.target = self
      item.state = mode == highlight.mode ? .on : .off
    }
    appendJSONActions(to:menu)
    menu.popUp(
      positioning: menu.items.first, at: NSPoint(x: 0, y: language.bounds.maxY + 3), in: language)
    window.makeFirstResponder(text)
  }
  @objc private func languagePicked(_ item: NSMenuItem) { setLanguage(item.tag) }
  func setLanguage(_ mode: Int) {
    highlight.changeMode(mode)
    language.title = " " + languageName(mode) + "  ⌄"
    updateFont()
  }
}
