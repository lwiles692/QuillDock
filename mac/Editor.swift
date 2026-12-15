import AppKit

final class Paper: NSTextView {
  var copyAndHide: (() -> Void)?
  var hideWindow: (() -> Void)?
  var runJSON: ((Int) -> Void)?
  var chooseLanguage: (() -> Void)?
  var scaleText: ((Int) -> Void)?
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
      return true
    }
    if flags == .command {
      switch event.keyCode {
      case 36, 76:
        if !hasMarkedText() { copyAndHide?() }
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
  override func cancelOperation(_ sender: Any?) {
    if hasMarkedText() { super.cancelOperation(sender) } else { hideWindow?() }
  }
  override func draw(_ dirtyRect: NSRect) {
    super.draw(dirtyRect)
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
