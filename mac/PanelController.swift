import AppKit

final class PanelController: NSObject, NSWindowDelegate {
  let panel = NSPanel(
    contentRect: NSRect(x: 0, y: 0, width: 680, height: 420),
    styleMask: [.titled, .closable, .resizable, .miniaturizable],
    backing: .buffered,
    defer: false)
  let editorView: EditorView
  let findBar = FindBarView()
  let shortcutButton = NSButton(title: "", target: nil, action: nil)
  let languageButton = NSButton(title: " 自动  ⌄", target: nil, action: nil)
  let copyButton = NSButton(title: "复制并收起  ⌘↩", target: nil, action: nil)
  let statusPill = NSButton(title: "", target: nil, action: nil)
  private let scrollView = NSScrollView()
  private enum StatusKind {
    case info
    case jsonError
    case updateAvailable
  }
  private var statusFadeTimer: Timer?
  private var statusKind: StatusKind = .info
  private var lastActionButtonActive: Bool?
  var onOpenUpdate: (() -> Void)?
  var pasteboard: NSPasteboard = .general {
    didSet { editorView.pasteboard = pasteboard }
  }

  init(draftPath: String?) {
    self.editorView = EditorView(draftPath: draftPath)
    super.init()
    configurePanel()
    configureLayout()
    wireCallbacks()
    updateActionButton()
    if qd_editor_restored_from_crash(editorView.core) {
      showStatus("已恢复上次异常中断前的草稿", isError: false, autoHide: true)
    }
  }

  private func configurePanel() {
    panel.title = "轻写"
    panel.isFloatingPanel = true
    panel.hidesOnDeactivate = false
    panel.isReleasedWhenClosed = false
    panel.titlebarAppearsTransparent = true
    panel.titlebarSeparatorStyle = .none
    panel.level = .floating
    panel.collectionBehavior = [.moveToActiveSpace, .fullScreenAuxiliary]
    panel.contentMinSize = NSSize(width: 420, height: 220)
    panel.isRestorable = false
    panel.delegate = self
    panel.backgroundColor = NSColor(name: nil) { appearance in
      EditorTheme.current(for: appearance).background
    }
    if let savedSize = UserDefaults.standard.string(forKey: "window_size_v2") {
      let sz = NSSizeFromString(savedSize)
      if sz.width >= 420 && sz.height >= 220 {
        panel.setContentSize(sz)
      }
    } else if let legacyFrame = UserDefaults.standard.string(forKey: "NSWindow Frame QuillDockFrame") {
      // R15: migrate v1 window dimensions once while keeping active-monitor center positioning.
      let parts = legacyFrame.split(separator: " ")
      if parts.count >= 4, let w = Double(parts[2]), let h = Double(parts[3]), w >= 420, h >= 220 {
        let sz = NSSize(width: w, height: h)
        panel.setContentSize(sz)
        UserDefaults.standard.set(NSStringFromSize(sz), forKey: "window_size_v2")
      }
    }
  }

  private func configureLayout() {
    let parent = panel.contentView!
    scrollView.hasVerticalScroller = true
    scrollView.autohidesScrollers = true
    scrollView.drawsBackground = false
    scrollView.borderType = .noBorder
    scrollView.documentView = editorView

    let divider = NSBox()
    divider.boxType = .separator

    shortcutButton.font = .systemFont(ofSize: 12, weight: .medium)
    shortcutButton.isBordered = false
    shortcutButton.contentTintColor = .secondaryLabelColor
    shortcutButton.image = NSImage(systemSymbolName: "keyboard", accessibilityDescription: nil)
    shortcutButton.imagePosition = .imageLeading
    shortcutButton.imageHugsTitle = true
    shortcutButton.toolTip = "点击选择或录制全局快捷键"
    shortcutButton.setAccessibilityLabel("呼出快捷键")

    languageButton.font = .systemFont(ofSize: 12, weight: .medium)
    languageButton.isBordered = false
    languageButton.contentTintColor = .secondaryLabelColor
    languageButton.image = NSImage(
      systemSymbolName: "chevron.left.forwardslash.chevron.right", accessibilityDescription: nil)
    languageButton.imagePosition = .imageLeading
    languageButton.imageHugsTitle = true
    languageButton.target = self
    languageButton.action = #selector(openLanguageMenu)
    languageButton.toolTip = "代码高亮与格式化工具 (⌘⇧L)"
    languageButton.setAccessibilityLabel("代码高亮与格式化")

    statusPill.isBordered = false
    statusPill.font = .systemFont(ofSize: 11, weight: .medium)
    statusPill.isHidden = true
    statusPill.target = self
    statusPill.action = #selector(statusClicked)
    statusPill.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)

    copyButton.target = self
    copyButton.action = #selector(copyAllAndHide)
    copyButton.bezelStyle = .rounded
    copyButton.controlSize = .large
    copyButton.font = .systemFont(ofSize: 13, weight: .medium)
    copyButton.toolTip = "复制全文并收起窗口"

    findBar.isHidden = true

    for v in [scrollView, findBar, divider, shortcutButton, languageButton, statusPill, copyButton] as [NSView] {
      v.translatesAutoresizingMaskIntoConstraints = false
      parent.addSubview(v)
    }

    NSLayoutConstraint.activate([
      divider.leadingAnchor.constraint(equalTo: parent.leadingAnchor),
      divider.trailingAnchor.constraint(equalTo: parent.trailingAnchor),
      divider.bottomAnchor.constraint(equalTo: parent.bottomAnchor, constant: -52),

      scrollView.topAnchor.constraint(equalTo: parent.topAnchor),
      scrollView.leadingAnchor.constraint(equalTo: parent.leadingAnchor),
      scrollView.trailingAnchor.constraint(equalTo: parent.trailingAnchor),
      scrollView.bottomAnchor.constraint(equalTo: divider.topAnchor),

      findBar.topAnchor.constraint(equalTo: parent.topAnchor, constant: 10),
      findBar.trailingAnchor.constraint(equalTo: parent.trailingAnchor, constant: -16),

      copyButton.trailingAnchor.constraint(equalTo: parent.trailingAnchor, constant: -14),
      copyButton.centerYAnchor.constraint(equalTo: parent.bottomAnchor, constant: -26),
      copyButton.widthAnchor.constraint(greaterThanOrEqualToConstant: 138),

      shortcutButton.leadingAnchor.constraint(equalTo: parent.leadingAnchor, constant: 18),
      shortcutButton.centerYAnchor.constraint(equalTo: copyButton.centerYAnchor),

      languageButton.leadingAnchor.constraint(equalTo: shortcutButton.trailingAnchor, constant: 14),
      languageButton.centerYAnchor.constraint(equalTo: copyButton.centerYAnchor),

      statusPill.leadingAnchor.constraint(greaterThanOrEqualTo: languageButton.trailingAnchor, constant: 10),
      statusPill.trailingAnchor.constraint(lessThanOrEqualTo: copyButton.leadingAnchor, constant: -8),
      statusPill.centerYAnchor.constraint(equalTo: copyButton.centerYAnchor),
    ])
    parent.layoutSubtreeIfNeeded()
    editorView.rebuildLayout()
  }

  private func wireCallbacks() {
    editorView.onCopyAndHide = { [weak self] in self?.copyAllAndHide() }
    editorView.onHideWindow = { [weak self] in self?.handleEscapeOrClose() }
    editorView.onOpenLanguage = { [weak self] in self?.openLanguageMenu() }
    editorView.onRunSmartFormat = { [weak self] op in self?.runSmartFormat(op) }
    editorView.onRunJSON = { [weak self] op in self?.runJSON(op) }
    editorView.onOpenFind = { [weak self] withReplace in self?.openFind(withReplace: withReplace) }
    editorView.onStateChanged = { [weak self] in self?.updateActionButton() }

    findBar.onQueryChanged = { [weak self] query, flags in
      guard let self = self else { return }
      var stats = QdSearchStats()
      let dirty = query.withCString { qd_editor_find(self.editorView.core, $0, flags, &stats) }
      self.editorView.handleDirty(dirty)
      self.findBar.updateStats(stats)
    }
    findBar.onStep = { [weak self] forward in
      guard let self = self else { return }
      var stats = QdSearchStats()
      let dirty = qd_editor_find_step(self.editorView.core, forward, &stats)
      self.editorView.handleDirty(dirty)
      self.findBar.updateStats(stats)
    }
    findBar.onReplaceOne = { [weak self] repl in
      guard let self = self else { return }
      var stats = QdSearchStats()
      let dirty = repl.withCString { qd_editor_replace_current(self.editorView.core, $0, &stats) }
      self.editorView.handleDirty(dirty)
      self.findBar.updateStats(stats)
    }
    findBar.onReplaceAll = { [weak self] repl in
      guard let self = self else { return }
      var stats = QdSearchStats()
      let dirty = repl.withCString { qd_editor_replace_all(self.editorView.core, $0, &stats) }
      self.editorView.handleDirty(dirty)
      self.findBar.updateStats(stats)
    }
    findBar.onClose = { [weak self] in
      self?.closeFind()
    }
  }

  func updateActionButton() {
    let active = !qd_editor_is_empty(editorView.core)
    guard lastActionButtonActive != active else { return }
    lastActionButtonActive = active
    copyButton.isEnabled = active
    copyButton.bezelColor = active ? NSColor(srgbRed: 0.29, green: 0.33, blue: 0.84, alpha: 1) : nil
    copyButton.attributedTitle = NSAttributedString(
      string: "复制并收起  ⌘↩",
      attributes: [
        .font: NSFont.systemFont(ofSize: 13, weight: .medium),
        .foregroundColor: active ? NSColor.white : NSColor.secondaryLabelColor,
      ])
  }

  private func modeDisplayName(_ mode: UInt8) -> String {
    guard let ptr = qd_mode_name(mode) else { return "自动" }
    return String(cString: ptr)
  }

  func setLanguage(_ mode: UInt8) {
    let dirty = qd_editor_set_mode(editorView.core, mode)
    languageButton.title = " " + modeDisplayName(mode) + "  ⌄"
    editorView.handleDirty(dirty)
  }

  @objc func openLanguageMenu() {
    let menu = NSMenu()
    let current = qd_editor_get_mode(editorView.core)
    let count = qd_mode_count()
    for i in 0..<count {
      if i == Int(QD_MODE_WEB) { menu.addItem(.separator()) }
      let item = menu.addItem(
        withTitle: modeDisplayName(UInt8(i)),
        action: #selector(languagePicked(_:)),
        keyEquivalent: "")
      item.tag = i
      item.target = self
      item.state = (UInt8(i) == current) ? .on : .off
    }
    appendFormatActions(to: menu)
    // Open upward above the bottom bar so formatting items are never clipped off-screen.
    let anchorY = -menu.size.height - 6
    menu.popUp(positioning: nil, at: NSPoint(x: 0, y: anchorY), in: languageButton)
    panel.makeFirstResponder(editorView)
  }

  func appendFormatActions(to menu: NSMenu) {
    menu.addItem(.separator())
    let jsonItems: [(String, String, NSEvent.ModifierFlags, Int)] = [
      ("格式化 JSON", "f", [.option, .shift], Int(QD_JSON_PRETTY)),
      ("压缩 JSON", "m", [.command, .shift], Int(QD_JSON_COMPACT)),
      ("校验 JSON", "k", [.command, .shift], Int(QD_JSON_VALIDATE)),
    ]
    for (title, key, mods, tag) in jsonItems {
      let item = menu.addItem(withTitle: title, action: #selector(jsonMenuAction(_:)), keyEquivalent: key)
      item.keyEquivalentModifierMask = mods
      item.target = self
      item.tag = tag
    }
    menu.addItem(.separator())
    let sqlPretty = menu.addItem(withTitle: "格式化 SQL", action: #selector(sqlMenuAction(_:)), keyEquivalent: "")
    sqlPretty.target = self
    sqlPretty.tag = Int(QD_SQL_PRETTY)
    let sqlCompact = menu.addItem(withTitle: "压缩 SQL", action: #selector(sqlMenuAction(_:)), keyEquivalent: "")
    sqlCompact.target = self
    sqlCompact.tag = Int(QD_SQL_COMPACT)
  }

  @objc private func languagePicked(_ item: NSMenuItem) {
    setLanguage(UInt8(item.tag))
  }

  @objc private func jsonMenuAction(_ item: NSMenuItem) {
    runJSON(UInt8(item.tag))
  }

  @objc private func sqlMenuAction(_ item: NSMenuItem) {
    runSQL(UInt8(item.tag))
  }

  func runSmartFormat(_ op: UInt8) {
    if qd_editor_should_format_as_sql(editorView.core) {
      runSQL(op)
    } else {
      runJSON(op)
    }
  }

  func runSQL(_ op: UInt8) {
    let res = qd_editor_run_sql(editorView.core, op)
    editorView.handleDirty(res.dirty)
    let scope = res.is_selection ? "选区" : "全文"
    switch Int(res.status) {
    case QD_SQL_STATUS_APPLIED, QD_SQL_STATUS_ALREADY:
      showStatus("\(scope) SQL 已\(res.pretty ? "格式化" : "压缩")", isError: false, autoHide: true)
    case QD_SQL_STATUS_TOO_LARGE:
      showStatus("SQL 输出过大", isError: true, autoHide: false)
    default:
      showStatus("无 SQL 内容可格式化", isError: false, autoHide: true)
    }
  }

  private func jsonErrorDescription(_ kind: UInt8) -> String {
    switch kind {
    case 1: return "输出过大"
    case 2: return "需要数字"
    case 3: return "多余的前导零"
    case 4: return "键名需要双引号"
    case 5: return "字符串中有控制字符"
    case 6: return "无效的 Unicode 转义"
    case 7: return "无效的转义"
    case 8: return "缺少结束引号"
    case 9: return "嵌套超出 512 层"
    case 10: return "缺少冒号"
    case 11: return "需要逗号或 }"
    case 12: return "需要逗号或 ]"
    case 13: return "多余的尾逗号"
    case 14: return "需要 JSON 值"
    case 15: return "无效的 JSON 值"
    case 16: return "值后有多余内容"
    default: return "语法错误"
    }
  }

  func runJSON(_ op: UInt8) {
    let res = qd_editor_run_json(editorView.core, op)
    editorView.handleDirty(res.dirty)
    let scope = res.is_selection ? "选区" : "全文"
    switch Int(res.status) {
    case QD_JSON_STATUS_VALID:
      showStatus("\(scope) JSON 校验通过", isError: false, autoHide: true)
    case QD_JSON_STATUS_ALREADY:
      showStatus("\(scope) JSON 已\(res.pretty ? "格式化" : "压缩")", isError: false, autoHide: true)
    case QD_JSON_STATUS_APPLIED:
      showStatus("\(scope) JSON 已\(res.pretty ? "格式化" : "压缩")", isError: false, autoHide: true)
    default:
      let msg = "\(scope)第 \(res.line) 行，第 \(res.column) 列 · \(jsonErrorDescription(res.error_kind))"
      showStatus(msg, isError: true, autoHide: false)
    }
  }

  func showStatus(_ message: String, isError: Bool, autoHide: Bool) {
    statusFadeTimer?.invalidate()
    statusKind = isError ? .jsonError : .info
    statusPill.attributedTitle = NSAttributedString(
      string: message,
      attributes: [
        .font: NSFont.systemFont(ofSize: 11, weight: .medium),
        .foregroundColor: isError ? NSColor.systemRed : NSColor.secondaryLabelColor,
      ])
    statusPill.toolTip = isError ? "点击跳转到出错位置" : message
    statusPill.isHidden = false
    if autoHide {
      statusFadeTimer = Timer.scheduledTimer(withTimeInterval: 3.0, repeats: false) { [weak self] _ in
        self?.statusPill.isHidden = true
      }
    }
  }

  func showUpdateHint(version: String) {
    // Do not clobber an active JSON error pill.
    if !statusPill.isHidden && statusKind == .jsonError {
      return
    }
    statusFadeTimer?.invalidate()
    statusKind = .updateAvailable
    statusPill.attributedTitle = NSAttributedString(
      string: "发现新版本 v\(version)",
      attributes: [
        .font: NSFont.systemFont(ofSize: 11, weight: .medium),
        .foregroundColor: NSColor.controlAccentColor,
      ])
    statusPill.toolTip = "点击查看更新详情"
    statusPill.isHidden = false
  }

  func clearUpdateHint() {
    if statusKind == .updateAvailable {
      statusFadeTimer?.invalidate()
      statusKind = .info
      statusPill.isHidden = true
    }
  }

  @objc private func statusClicked() {
    switch statusKind {
    case .jsonError:
      let dirty = qd_editor_jump_to_json_error(editorView.core)
      editorView.handleDirty(dirty)
      panel.makeFirstResponder(editorView)
    case .updateAvailable:
      onOpenUpdate?()
    case .info:
      break
    }
  }

  func openFind(withReplace: Bool) {
    var len = 0
    var initial: String?
    if let ptr = qd_editor_copy_selection_utf8(editorView.core, &len) {
      if len > 0 {
        initial = String(decoding: UnsafeRawBufferPointer(start: ptr, count: len), as: UTF8.self)
      }
      qd_string_free(ptr, len)
    }
    findBar.present(withReplace: withReplace, initialQuery: initial)
  }

  func closeFind() {
    guard !findBar.isHidden else { return }
    findBar.isHidden = true
    editorView.handleDirty(qd_editor_clear_search(editorView.core))
    panel.makeFirstResponder(editorView)
  }

  func handleEscapeOrClose() {
    if !findBar.isHidden {
      closeFind()
      return
    }
    hide()
  }

  @objc func copyAllAndHide() {
    guard !editorView.hasMarkedText() else { return }
    let content = editorView.exportAllString()
    guard !content.isEmpty else {
      NSSound.beep()
      return
    }
    pasteboard.clearContents()
    guard pasteboard.setString(content, forType: .string) else {
      NSSound.beep()
      return
    }
    hide()
  }

  /// Summons the floating panel centered on the screen currently under the mouse cursor.
  func positionOnActiveScreen() {
    let mouse = NSEvent.mouseLocation
    let screen = NSScreen.screens.first(where: { NSMouseInRect(mouse, $0.frame, false) }) ?? NSScreen.main
    guard let visible = screen?.visibleFrame else {
      panel.center()
      return
    }
    var frame = panel.frame
    frame.size.width = min(frame.size.width, visible.width - 24)
    frame.size.height = min(frame.size.height, visible.height - 24)
    frame.origin.x = visible.midX - frame.width * 0.5
    frame.origin.y = visible.midY - frame.height * 0.5 + visible.height * 0.06
    panel.setFrame(frame, display: false)
  }

  func show() {
    positionOnActiveScreen()
    NSApp.activate(ignoringOtherApps: true)
    panel.makeKeyAndOrderFront(nil)
    panel.makeFirstResponder(editorView)
    editorView.setBlinkActive(true)
    editorView.resetCaretBlink()
    editorView.needsDisplay = true
  }

  func hide() {
    editorView.setBlinkActive(false)
    editorView.flushDraftNow()
    UserDefaults.standard.set(NSStringFromSize(panel.contentLayoutRect.size), forKey: "window_size_v2")
    panel.orderOut(nil)
    if NSApp.isActive { NSApp.hide(nil) }
  }

  func windowDidBecomeKey(_ notification: Notification) {
    editorView.setBlinkActive(true)
    editorView.setNeedsDisplay(editorView.caretInvalidationRect())
  }

  func windowDidResignKey(_ notification: Notification) {
    editorView.setBlinkActive(false)
    editorView.setNeedsDisplay(editorView.caretInvalidationRect())
  }

  func windowShouldClose(_ sender: NSWindow) -> Bool {
    hide()
    return false
  }

  func windowDidMiniaturize(_ notification: Notification) {
    panel.deminiaturize(nil)
    hide()
  }

  func windowDidResize(_ notification: Notification) {
    editorView.layoutCache.updateWrapWidth(editorView.currentWrapWidth())
    editorView.syncDocumentHeight()
    editorView.needsDisplay = true
  }
}
