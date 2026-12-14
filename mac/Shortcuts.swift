import AppKit
import Carbon

private let signature: OSType = 0x5144_4F43
private func onShortcut(
  _ handler: EventHandlerCallRef?, _ event: EventRef?, _ data: UnsafeMutableRawPointer?
) -> OSStatus {
  guard let event = event, let data = data else { return OSStatus(eventNotHandledErr) }
  var eventID = EventHotKeyID()
  guard
    GetEventParameter(
      event, EventParamName(kEventParamDirectObject), EventParamType(typeEventHotKeyID),
      nil, MemoryLayout<EventHotKeyID>.size, nil, &eventID) == noErr,
    eventID.signature == signature
  else { return OSStatus(eventNotHandledErr) }
  let manager = Unmanaged<Shortcuts>.fromOpaque(data).takeUnretainedValue()
  if GetEventKind(event) == UInt32(kEventHotKeyReleased) {
    manager.held = false
  } else if !manager.held {
    manager.held = true
    manager.onToggle?()
  }
  return noErr
}

/// System registration only. No keyboard monitoring, event taps or Accessibility access.
final class Shortcuts {
  struct Choice {
    let title: String
    let key: Int
    let modifiers: Int
  }
  static let choices = [
    Choice(title: "⌃⇧Space", key: kVK_Space, modifiers: controlKey | shiftKey),
    Choice(title: "⌃⇧J", key: kVK_ANSI_J, modifiers: controlKey | shiftKey),
    Choice(title: "⌃⌥J", key: kVK_ANSI_J, modifiers: controlKey | optionKey),
    Choice(title: "⌥⇧Space", key: kVK_Space, modifiers: optionKey | shiftKey),
  ]
  private var handler: EventHandlerRef?
  private var registered: EventHotKeyRef?
  private(set) var index: Int?
  fileprivate var held = false
  var onToggle: (() -> Void)?
  var title: String { index.map { Self.choices[$0].title } ?? "设置快捷键" }
  init() {
    var spec = [
      EventTypeSpec(
        eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed)),
      EventTypeSpec(
        eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyReleased)),
    ]
    InstallEventHandler(
      GetApplicationEventTarget(), onShortcut, 2, &spec,
      Unmanaged.passUnretained(self).toOpaque(), &handler)
  }
  func start() {
    let preferred = UserDefaults.standard.integer(forKey: "shortcut")
    if !use(preferred) {
      for i in Self.choices.indices where use(i) { break }
    }
  }
  @discardableResult func use(_ i: Int) -> Bool {
    guard handler != nil, Self.choices.indices.contains(i) else { return false }
    if i == index { return true }
    let choice = Self.choices[i]
    var newRef: EventHotKeyRef?
    let result = RegisterEventHotKey(
      UInt32(choice.key), UInt32(choice.modifiers),
      EventHotKeyID(signature: signature, id: UInt32(i + 1)), GetApplicationEventTarget(),
      UInt32(kEventHotKeyExclusive),
      &newRef)
    guard result == noErr, let newRef = newRef else { return false }
    if let registered = registered { UnregisterEventHotKey(registered) }
    registered = newRef
    index = i
    held = false
    return true
  }
  deinit {
    if let registered = registered { UnregisterEventHotKey(registered) }
    if let handler = handler { RemoveEventHandler(handler) }
  }
}
