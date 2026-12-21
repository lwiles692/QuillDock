import AppKit

final class FindBarView: NSView, NSTextFieldDelegate {
  let queryField = NSTextField()
  let replaceField = NSTextField()
  private let countLabel = NSTextField(labelWithString: "")
  private let caseButton = NSButton(title: "Aa", target: nil, action: nil)
  private let wordButton = NSButton(title: "\\b", target: nil, action: nil)
  private let regexButton = NSButton(title: ".*", target: nil, action: nil)
  private let prevButton = NSButton(title: "↑", target: nil, action: nil)
  private let nextButton = NSButton(title: "↓", target: nil, action: nil)
  private let closeButton = NSButton(title: "×", target: nil, action: nil)
  private let replaceRow = NSView()
  private let replaceOneButton = NSButton(title: "替换", target: nil, action: nil)
  private let replaceAllButton = NSButton(title: "全部", target: nil, action: nil)

  private var caseSensitive = false
  private var wholeWord = false
  private var useRegex = false
  private(set) var showsReplace = false
  private var heightConstraint: NSLayoutConstraint!

  var onQueryChanged: ((String, UInt32) -> Void)?
  var onStep: ((Bool) -> Void)?
  var onReplaceOne: ((String) -> Void)?
  var onReplaceAll: ((String) -> Void)?
  var onClose: (() -> Void)?

  var flags: UInt32 {
    var f: UInt32 = 0
    if caseSensitive { f |= UInt32(QD_SEARCH_CASE_SENSITIVE) }
    if useRegex { f |= UInt32(QD_SEARCH_REGEX) }
    if wholeWord { f |= UInt32(QD_SEARCH_WHOLE_WORD) }
    return f
  }

  override init(frame frameRect: NSRect) {
    super.init(frame: frameRect)
    wantsLayer = true
    layer?.cornerRadius = 8
    layer?.borderWidth = 1
    shadow = {
      let s = NSShadow()
      s.shadowBlurRadius = 10
      s.shadowOffset = NSSize(width: 0, height: -2)
      s.shadowColor = NSColor.black.withAlphaComponent(0.14)
      return s
    }()
    setupUI()
    applyAppearance()
  }

  required init?(coder: NSCoder) { fatalError("unsupported") }

  private func styleToggle(_ button: NSButton, _ tip: String, _ action: Selector) {
    button.bezelStyle = .rounded
    button.controlSize = .small
    button.font = .monospacedSystemFont(ofSize: 11, weight: .medium)
    button.setButtonType(.pushOnPushOff)
    button.target = self
    button.action = action
    button.toolTip = tip
  }

  private func styleAction(_ button: NSButton, _ tip: String, _ action: Selector) {
    button.bezelStyle = .rounded
    button.controlSize = .small
    button.font = .systemFont(ofSize: 11, weight: .medium)
    button.target = self
    button.action = action
    button.toolTip = tip
  }

  private func setupUI() {
    queryField.placeholderString = "查找…"
    queryField.font = .systemFont(ofSize: 12)
    queryField.focusRingType = .none
    queryField.delegate = self

    replaceField.placeholderString = "替换为…"
    replaceField.font = .systemFont(ofSize: 12)
    replaceField.focusRingType = .none
    replaceField.delegate = self

    countLabel.font = .monospacedDigitSystemFont(ofSize: 11, weight: .regular)
    countLabel.textColor = .secondaryLabelColor
    countLabel.alignment = .right
    countLabel.setContentHuggingPriority(.required, for: .horizontal)

    styleToggle(caseButton, "区分大小写", #selector(toggleCase))
    styleToggle(wordButton, "全词匹配", #selector(toggleWord))
    styleToggle(regexButton, "正则表达式", #selector(toggleRegex))
    styleAction(prevButton, "上一个 (⇧↩)", #selector(goPrev))
    styleAction(nextButton, "下一个 (↩)", #selector(goNext))
    styleAction(closeButton, "关闭 (Esc)", #selector(closeClicked))
    styleAction(replaceOneButton, "替换当前", #selector(replaceOne))
    styleAction(replaceAllButton, "全部替换", #selector(replaceAll))

    let topRow = NSStackView(views: [
      queryField, caseButton, wordButton, regexButton, countLabel, prevButton, nextButton,
      closeButton,
    ])
    topRow.orientation = .horizontal
    topRow.spacing = 4
    topRow.alignment = .centerY

    let repStack = NSStackView(views: [replaceField, replaceOneButton, replaceAllButton])
    repStack.orientation = .horizontal
    repStack.spacing = 4
    repStack.alignment = .centerY
    repStack.translatesAutoresizingMaskIntoConstraints = false
    replaceRow.addSubview(repStack)
    NSLayoutConstraint.activate([
      repStack.leadingAnchor.constraint(equalTo: replaceRow.leadingAnchor),
      repStack.trailingAnchor.constraint(equalTo: replaceRow.trailingAnchor),
      repStack.topAnchor.constraint(equalTo: replaceRow.topAnchor),
      repStack.bottomAnchor.constraint(equalTo: replaceRow.bottomAnchor),
    ])

    let stack = NSStackView(views: [topRow, replaceRow])
    stack.orientation = .vertical
    stack.spacing = 6
    stack.alignment = .leading
    stack.translatesAutoresizingMaskIntoConstraints = false
    addSubview(stack)

    heightConstraint = heightAnchor.constraint(equalToConstant: 38)
    NSLayoutConstraint.activate([
      widthAnchor.constraint(equalToConstant: 392),
      heightConstraint,
      queryField.widthAnchor.constraint(greaterThanOrEqualToConstant: 140),
      countLabel.widthAnchor.constraint(greaterThanOrEqualToConstant: 42),
      replaceField.widthAnchor.constraint(greaterThanOrEqualToConstant: 240),
      stack.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 8),
      stack.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -8),
      stack.centerYAnchor.constraint(equalTo: centerYAnchor),
      topRow.widthAnchor.constraint(equalTo: stack.widthAnchor),
      replaceRow.widthAnchor.constraint(equalTo: stack.widthAnchor),
    ])
    replaceRow.isHidden = true
  }

  func applyAppearance() {
    let dark = effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
    layer?.backgroundColor =
      (dark
      ? NSColor(srgbRed: 0.16, green: 0.17, blue: 0.20, alpha: 0.96)
      : NSColor(srgbRed: 0.98, green: 0.98, blue: 0.99, alpha: 0.96)).cgColor
    layer?.borderColor = NSColor.separatorColor.cgColor
  }

  override func viewDidChangeEffectiveAppearance() {
    super.viewDidChangeEffectiveAppearance()
    applyAppearance()
  }

  func present(withReplace: Bool, initialQuery: String? = nil) {
    showsReplace = withReplace
    replaceRow.isHidden = !withReplace
    heightConstraint.constant = withReplace ? 70 : 38
    isHidden = false
    if let q = initialQuery, !q.isEmpty, !q.contains("\n") {
      queryField.stringValue = q
      onQueryChanged?(q, flags)
    }
    window?.makeFirstResponder(queryField)
    queryField.selectText(nil)
  }

  func updateStats(_ stats: QdSearchStats) {
    if queryField.stringValue.isEmpty {
      countLabel.stringValue = ""
      countLabel.textColor = .secondaryLabelColor
    } else if stats.invalid_regex {
      countLabel.stringValue = "无效正则"
      countLabel.textColor = .systemRed
    } else if stats.count == 0 {
      countLabel.stringValue = "0/0"
      countLabel.textColor = .secondaryLabelColor
    } else {
      countLabel.stringValue = "\(stats.active_index + 1)/\(stats.count)"
      countLabel.textColor = .secondaryLabelColor
    }
  }

  func controlTextDidChange(_ obj: Notification) {
    if (obj.object as? NSTextField) === queryField {
      onQueryChanged?(queryField.stringValue, flags)
    }
  }

  func control(_ control: NSControl, textView: NSTextView, doCommandBy selector: Selector) -> Bool {
    if selector == #selector(cancelOperation(_:)) {
      onClose?()
      return true
    }
    if selector == #selector(insertNewline(_:)) {
      if control === replaceField {
        onReplaceOne?(replaceField.stringValue)
      } else {
        let shift = NSApp.currentEvent?.modifierFlags.contains(.shift) == true
        onStep?(!shift)
      }
      return true
    }
    return false
  }

  @objc private func toggleCase() {
    caseSensitive = caseButton.state == .on
    onQueryChanged?(queryField.stringValue, flags)
  }
  @objc private func toggleWord() {
    wholeWord = wordButton.state == .on
    onQueryChanged?(queryField.stringValue, flags)
  }
  @objc private func toggleRegex() {
    useRegex = regexButton.state == .on
    onQueryChanged?(queryField.stringValue, flags)
  }
  @objc private func goPrev() { onStep?(false) }
  @objc private func goNext() { onStep?(true) }
  @objc private func replaceOne() { onReplaceOne?(replaceField.stringValue) }
  @objc private func replaceAll() { onReplaceAll?(replaceField.stringValue) }
  @objc private func closeClicked() { onClose?() }
}
