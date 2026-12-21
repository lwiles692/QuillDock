import AppKit
import Carbon

private let hotkeySignature: OSType = 0x5144_4F43

private func onCarbonHotkey(
  _ handler: EventHandlerCallRef?, _ event: EventRef?, _ data: UnsafeMutableRawPointer?
) -> OSStatus {
  guard let event = event, let data = data else { return OSStatus(eventNotHandledErr) }
  var eventID = EventHotKeyID()
  guard
    GetEventParameter(
      event, EventParamName(kEventParamDirectObject), EventParamType(typeEventHotKeyID),
      nil, MemoryLayout<EventHotKeyID>.size, nil, &eventID) == noErr,
    eventID.signature == hotkeySignature
  else { return OSStatus(eventNotHandledErr) }
  let manager = Unmanaged<HotkeyManager>.fromOpaque(data).takeUnretainedValue()
  let kind = GetEventKind(event)
  if kind == UInt32(kEventHotKeyReleased) {
    manager.resetHeld()
    return noErr
  }
  manager.handlePress()
  return noErr
}

/// System hotkey registration using Carbon RegisterEventHotKey (no Accessibility permissions).
/// Guards against the v1 stuck `held` bug by resetting on app deactivation, system wake, and a
/// short debounce timestamp instead of blindly trusting key-release delivery.
final class HotkeyManager {
  struct Binding: Equatable {
    let modifiers: UInt32
    let keyCode: UInt32  // Logical ASCII uppercase / 0x20 / 0x70..0x7B

    var spec: QdHotkeySpec { QdHotkeySpec(modifiers: modifiers, key_code: keyCode) }
    var isValid: Bool { qd_hotkey_validate(spec) }

    var displayTitle: String {
      var len = 0
      guard let ptr = qd_hotkey_format(spec, true, &len) else { return "设置快捷键" }
      defer { qd_string_free(ptr, len) }
      return String(decoding: UnsafeRawBufferPointer(start: ptr, count: len), as: UTF8.self)
    }

    var storageValue: String { "\(modifiers):\(keyCode)" }

    static func fromStorage(_ raw: String?) -> Binding? {
      guard let raw = raw else { return nil }
      let parts = raw.split(separator: ":")
      guard parts.count == 2, let m = UInt32(parts[0]), let k = UInt32(parts[1]) else { return nil }
      let b = Binding(modifiers: m, keyCode: k)
      return b.isValid ? b : nil
    }

    var carbonModifiers: UInt32 {
      var out: UInt32 = 0
      if modifiers & UInt32(QD_MOD_CTRL) != 0 { out |= UInt32(controlKey) }
      if modifiers & UInt32(QD_MOD_SHIFT) != 0 { out |= UInt32(shiftKey) }
      if modifiers & UInt32(QD_MOD_ALT) != 0 { out |= UInt32(optionKey) }
      if modifiers & UInt32(QD_MOD_META) != 0 { out |= UInt32(cmdKey) }
      return out
    }

    var carbonKeyCode: UInt32? {
      switch keyCode {
      case 0x20: return UInt32(kVK_Space)
      case 0x41: return UInt32(kVK_ANSI_A)
      case 0x42: return UInt32(kVK_ANSI_B)
      case 0x43: return UInt32(kVK_ANSI_C)
      case 0x44: return UInt32(kVK_ANSI_D)
      case 0x45: return UInt32(kVK_ANSI_E)
      case 0x46: return UInt32(kVK_ANSI_F)
      case 0x47: return UInt32(kVK_ANSI_G)
      case 0x48: return UInt32(kVK_ANSI_H)
      case 0x49: return UInt32(kVK_ANSI_I)
      case 0x4A: return UInt32(kVK_ANSI_J)
      case 0x4B: return UInt32(kVK_ANSI_K)
      case 0x4C: return UInt32(kVK_ANSI_L)
      case 0x4D: return UInt32(kVK_ANSI_M)
      case 0x4E: return UInt32(kVK_ANSI_N)
      case 0x4F: return UInt32(kVK_ANSI_O)
      case 0x50: return UInt32(kVK_ANSI_P)
      case 0x51: return UInt32(kVK_ANSI_Q)
      case 0x52: return UInt32(kVK_ANSI_R)
      case 0x53: return UInt32(kVK_ANSI_S)
      case 0x54: return UInt32(kVK_ANSI_T)
      case 0x55: return UInt32(kVK_ANSI_U)
      case 0x56: return UInt32(kVK_ANSI_V)
      case 0x57: return UInt32(kVK_ANSI_W)
      case 0x58: return UInt32(kVK_ANSI_X)
      case 0x59: return UInt32(kVK_ANSI_Y)
      case 0x5A: return UInt32(kVK_ANSI_Z)
      case 0x30: return UInt32(kVK_ANSI_0)
      case 0x31: return UInt32(kVK_ANSI_1)
      case 0x32: return UInt32(kVK_ANSI_2)
      case 0x33: return UInt32(kVK_ANSI_3)
      case 0x34: return UInt32(kVK_ANSI_4)
      case 0x35: return UInt32(kVK_ANSI_5)
      case 0x36: return UInt32(kVK_ANSI_6)
      case 0x37: return UInt32(kVK_ANSI_7)
      case 0x38: return UInt32(kVK_ANSI_8)
      case 0x39: return UInt32(kVK_ANSI_9)
      case 0x70: return UInt32(kVK_F1)
      case 0x71: return UInt32(kVK_F2)
      case 0x72: return UInt32(kVK_F3)
      case 0x73: return UInt32(kVK_F4)
      case 0x74: return UInt32(kVK_F5)
      case 0x75: return UInt32(kVK_F6)
      case 0x76: return UInt32(kVK_F7)
      case 0x77: return UInt32(kVK_F8)
      case 0x78: return UInt32(kVK_F9)
      case 0x79: return UInt32(kVK_F10)
      case 0x7A: return UInt32(kVK_F11)
      case 0x7B: return UInt32(kVK_F12)
      default: return nil
      }
    }

    static func from(event: NSEvent) -> Binding? {
      var mods: UInt32 = 0
      let flags = event.modifierFlags
      if flags.contains(.control) { mods |= UInt32(QD_MOD_CTRL) }
      if flags.contains(.shift) { mods |= UInt32(QD_MOD_SHIFT) }
      if flags.contains(.option) { mods |= UInt32(QD_MOD_ALT) }
      if flags.contains(.command) { mods |= UInt32(QD_MOD_META) }
      let logical: UInt32?
      switch Int(event.keyCode) {
      case kVK_Space: logical = 0x20
      case kVK_ANSI_A: logical = 0x41
      case kVK_ANSI_B: logical = 0x42
      case kVK_ANSI_C: logical = 0x43
      case kVK_ANSI_D: logical = 0x44
      case kVK_ANSI_E: logical = 0x45
      case kVK_ANSI_F: logical = 0x46
      case kVK_ANSI_G: logical = 0x47
      case kVK_ANSI_H: logical = 0x48
      case kVK_ANSI_I: logical = 0x49
      case kVK_ANSI_J: logical = 0x4A
      case kVK_ANSI_K: logical = 0x4B
      case kVK_ANSI_L: logical = 0x4C
      case kVK_ANSI_M: logical = 0x4D
      case kVK_ANSI_N: logical = 0x4E
      case kVK_ANSI_O: logical = 0x4F
      case kVK_ANSI_P: logical = 0x50
      case kVK_ANSI_Q: logical = 0x51
      case kVK_ANSI_R: logical = 0x52
      case kVK_ANSI_S: logical = 0x53
      case kVK_ANSI_T: logical = 0x54
      case kVK_ANSI_U: logical = 0x55
      case kVK_ANSI_V: logical = 0x56
      case kVK_ANSI_W: logical = 0x57
      case kVK_ANSI_X: logical = 0x58
      case kVK_ANSI_Y: logical = 0x59
      case kVK_ANSI_Z: logical = 0x5A
      case kVK_ANSI_0: logical = 0x30
      case kVK_ANSI_1: logical = 0x31
      case kVK_ANSI_2: logical = 0x32
      case kVK_ANSI_3: logical = 0x33
      case kVK_ANSI_4: logical = 0x34
      case kVK_ANSI_5: logical = 0x35
      case kVK_ANSI_6: logical = 0x36
      case kVK_ANSI_7: logical = 0x37
      case kVK_ANSI_8: logical = 0x38
      case kVK_ANSI_9: logical = 0x39
      case kVK_F1: logical = 0x70
      case kVK_F2: logical = 0x71
      case kVK_F3: logical = 0x72
      case kVK_F4: logical = 0x73
      case kVK_F5: logical = 0x74
      case kVK_F6: logical = 0x75
      case kVK_F7: logical = 0x76
      case kVK_F8: logical = 0x77
      case kVK_F9: logical = 0x78
      case kVK_F10: logical = 0x79
      case kVK_F11: logical = 0x7A
      case kVK_F12: logical = 0x7B
      default: logical = nil
      }
      guard let k = logical else { return nil }
      let b = Binding(modifiers: mods, keyCode: k)
      return b.isValid ? b : nil
    }
  }

  static let presets: [Binding] = [
    Binding(modifiers: UInt32(QD_MOD_CTRL | QD_MOD_SHIFT), keyCode: 0x20),
    Binding(modifiers: UInt32(QD_MOD_CTRL | QD_MOD_SHIFT), keyCode: 0x4A),
    Binding(modifiers: UInt32(QD_MOD_CTRL | QD_MOD_ALT), keyCode: 0x4A),
    Binding(modifiers: UInt32(QD_MOD_ALT | QD_MOD_SHIFT), keyCode: 0x20),
  ]

  private var handler: EventHandlerRef?
  private var registered: EventHotKeyRef?
  private(set) var current: Binding?
  private var held = false
  private var lastPressTime: TimeInterval = 0
  private let defaultsKey = "hotkey_binding_v2"
  var onToggle: (() -> Void)?

  var title: String { current?.displayTitle ?? "设置快捷键" }

  init() {
    var spec = [
      EventTypeSpec(
        eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed)),
      EventTypeSpec(
        eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyReleased)),
    ]
    InstallEventHandler(
      GetApplicationEventTarget(), onCarbonHotkey, 2, &spec,
      Unmanaged.passUnretained(self).toOpaque(), &handler)
    NSWorkspace.shared.notificationCenter.addObserver(
      forName: NSWorkspace.didWakeNotification, object: nil, queue: .main
    ) { [weak self] _ in self?.resetHeld() }
    NotificationCenter.default.addObserver(
      forName: NSApplication.didResignActiveNotification, object: nil, queue: .main
    ) { [weak self] _ in self?.resetHeld() }
  }

  func resetHeld() {
    held = false
  }

  fileprivate func handlePress() {
    let now = ProcessInfo.processInfo.systemUptime
    // Protect against stuck `held` state if a release event was dropped across sleep/lock.
    if held && (now - lastPressTime) < 1.2 {
      return
    }
    held = true
    lastPressTime = now
    onToggle?()
  }

  func start() {
    if let saved = Binding.fromStorage(UserDefaults.standard.string(forKey: defaultsKey)),
      register(saved, persist: false)
    {
      return
    }
    // Migrate legacy v1 index if present.
    let legacyIdx = UserDefaults.standard.integer(forKey: "shortcut")
    if Self.presets.indices.contains(legacyIdx), register(Self.presets[legacyIdx], persist: false) {
      return
    }
    for preset in Self.presets where register(preset, persist: false) {
      break
    }
  }

  @discardableResult
  func register(_ binding: Binding, persist: Bool = true) -> Bool {
    guard handler != nil, binding.isValid, let vk = binding.carbonKeyCode else { return false }
    if current == binding { return true }
    var newRef: EventHotKeyRef?
    let res = RegisterEventHotKey(
      vk, binding.carbonModifiers,
      EventHotKeyID(signature: hotkeySignature, id: 1), GetApplicationEventTarget(),
      UInt32(kEventHotKeyExclusive), &newRef)
    guard res == noErr, let newRef = newRef else { return false }
    if let old = registered { UnregisterEventHotKey(old) }
    registered = newRef
    current = binding
    held = false
    if persist {
      UserDefaults.standard.set(binding.storageValue, forKey: defaultsKey)
    }
    return true
  }

  deinit {
    if let old = registered { UnregisterEventHotKey(old) }
    if let h = handler { RemoveEventHandler(h) }
  }
}

/// Minimal popover letting the user pick a preset or press a custom shortcut combination.
final class HotkeyRecorderController: NSViewController {
  private let manager: HotkeyManager
  private let statusLabel = NSTextField(labelWithString: "按下新快捷键组合（Esc 取消）…")
  private var monitor: Any?
  var onChanged: (() -> Void)?

  init(manager: HotkeyManager) {
    self.manager = manager
    super.init(nibName: nil, bundle: nil)
  }
  required init?(coder: NSCoder) { fatalError("unsupported") }

  override func loadView() {
    let root = NSView(frame: NSRect(x: 0, y: 0, width: 260, height: 170))
    statusLabel.font = .systemFont(ofSize: 12, weight: .medium)
    statusLabel.alignment = .center
    statusLabel.textColor = .secondaryLabelColor

    let stack = NSStackView()
    stack.orientation = .vertical
    stack.spacing = 6
    stack.alignment = .centerX
    stack.translatesAutoresizingMaskIntoConstraints = false

    let heading = NSTextField(labelWithString: "录制或选择全局快捷键")
    heading.font = .systemFont(ofSize: 12, weight: .semibold)
    stack.addArrangedSubview(heading)
    stack.addArrangedSubview(statusLabel)

    let grid = NSStackView()
    grid.orientation = .vertical
    grid.spacing = 4
    for (idx, preset) in HotkeyManager.presets.enumerated() {
      let btn = NSButton(title: preset.displayTitle, target: self, action: #selector(pickPreset(_:)))
      btn.tag = idx
      btn.bezelStyle = .rounded
      btn.controlSize = .small
      btn.state = manager.current == preset ? .on : .off
      btn.widthAnchor.constraint(equalToConstant: 180).isActive = true
      grid.addArrangedSubview(btn)
    }
    stack.addArrangedSubview(grid)

    root.addSubview(stack)
    NSLayoutConstraint.activate([
      stack.centerXAnchor.constraint(equalTo: root.centerXAnchor),
      stack.centerYAnchor.constraint(equalTo: root.centerYAnchor),
      stack.leadingAnchor.constraint(greaterThanOrEqualTo: root.leadingAnchor, constant: 12),
      stack.trailingAnchor.constraint(lessThanOrEqualTo: root.trailingAnchor, constant: -12),
    ])
    self.view = root
  }

  override func viewDidAppear() {
    super.viewDidAppear()
    monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
      guard let self = self else { return event }
      if event.keyCode == 53 {  // Esc
        self.dismiss(nil)
        return nil
      }
      guard let binding = HotkeyManager.Binding.from(event: event) else {
        self.statusLabel.stringValue = "需包含修饰键（如 ⌃/⌥/⌘）与字母/空格/F键"
        self.statusLabel.textColor = .systemOrange
        return nil
      }
      if self.manager.register(binding) {
        self.onChanged?()
        self.dismiss(nil)
      } else {
        self.statusLabel.stringValue = "\(binding.displayTitle) 已被其他应用占用"
        self.statusLabel.textColor = .systemRed
      }
      return nil
    }
  }

  override func viewWillDisappear() {
    super.viewWillDisappear()
    if let m = monitor {
      NSEvent.removeMonitor(m)
      monitor = nil
    }
  }

  @objc private func pickPreset(_ sender: NSButton) {
    let preset = HotkeyManager.presets[sender.tag]
    if manager.register(preset) {
      onChanged?()
      dismiss(nil)
    } else {
      statusLabel.stringValue = "\(preset.displayTitle) 不可用"
      statusLabel.textColor = .systemRed
    }
  }
}
