import AppKit

final class Controller: NSObject, NSApplicationDelegate, NSWindowDelegate {
  private var editor: Editor!
  private var status: NSStatusItem!
  private var shortcuts: Shortcuts!
  func applicationDidFinishLaunching(_ notification: Notification) {
    if Bundle.main.bundleIdentifier == "local.quilldock.editor",
      let existing = NSRunningApplication.runningApplications(
        withBundleIdentifier: "local.quilldock.editor"
      )
      .first(where: {
        $0.processIdentifier != ProcessInfo.processInfo.processIdentifier && !$0.isTerminated
      })
    {
      existing.activate(options: [.activateAllWindows, .activateIgnoringOtherApps])
      DistributedNotificationCenter.default().postNotificationName(
        Notification.Name("local.quilldock.editor.reopen"), object: nil, userInfo: nil,
        deliverImmediately: true)
      NSApp.terminate(nil)
      return
    }
    DistributedNotificationCenter.default().addObserver(
      self, selector: #selector(reopen),
      name: Notification.Name("local.quilldock.editor.reopen"), object: nil)
    editor = Editor()
    editor.window.delegate = self
    shortcuts = Shortcuts()
    shortcuts.onToggle = { [weak self] in self?.toggle() }
    shortcuts.start()
    setupEditCommands()
    status = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
    status.button?.image = NSImage(
      systemSymbolName: "square.and.pencil", accessibilityDescription: "轻写")
    status.button?.target = self
    status.button?.action = #selector(statusClick)
    status.button?.sendAction(on: [.leftMouseUp, .rightMouseUp])
    editor.shortcut.target = self
    editor.shortcut.action = #selector(showOptions)
    updateLabel()
    if !CommandLine.arguments.contains("--background") || shortcuts.index == nil { editor.show() }
    #if CHECKS
      DispatchQueue.main.asyncAfter(deadline: .now() + 0.25) {
        runChecks(editor: self.editor, shortcuts: self.shortcuts)
      }
    #endif
  }
  func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool
  {
    editor?.show()
    return false
  }
  @objc private func reopen() { editor?.show() }
  func windowShouldClose(_ sender: NSWindow) -> Bool {
    editor.hide()
    return false
  }
  func windowDidMiniaturize(_ notification: Notification) {
    editor.window.deminiaturize(nil)
    editor.hide()
  }
  @objc private func toggle() {
    if editor.window.isKeyWindow && editor.window.isVisible { editor.hide() } else { editor.show() }
  }
  @objc private func statusClick(_ sender: NSStatusBarButton) {
    if NSApp.currentEvent?.type == .rightMouseUp
      || NSApp.currentEvent?.modifierFlags.contains(.control) == true
    {
      let menu = NSMenu()
      menu.addItem(make("显示或收起", #selector(toggle)))
      menu.setSubmenu(
        options(), for: menu.addItem(withTitle: "呼出快捷键", action: nil, keyEquivalent: ""))
      menu.addItem(.separator())
      menu.addItem(make("退出轻写", #selector(quit), "q"))
      menu.popUp(positioning: nil, at: NSPoint(x: 0, y: sender.bounds.maxY + 3), in: sender)
    } else {
      toggle()
    }
  }
  private func updateLabel() {
    editor.shortcut.title = " " + shortcuts.title + "  ⌄"
    status.button?.toolTip = "轻写  \(shortcuts.title) · 右键打开菜单"
  }
  private func options() -> NSMenu {
    let menu = NSMenu()
    menu.addItem(withTitle: "全局呼出快捷键", action: nil, keyEquivalent: "")
    for (index, c) in Shortcuts.choices.enumerated() {
      let item = make(c.title, #selector(selectOption(_:)))
      item.tag = index
      item.state = shortcuts.index == index ? .on : .off
      menu.addItem(item)
    }
    return menu
  }
  @objc private func selectOption(_ item: NSMenuItem) {
    if shortcuts.use(item.tag) {
      UserDefaults.standard.set(item.tag, forKey: "shortcut")
      updateLabel()
    } else {
      let alert = NSAlert()
      alert.messageText = "该快捷键不可用，请换一个组合。"
      alert.runModal()
    }
  }
  @objc private func showOptions() {
    let button = editor.shortcut
    options().popUp(positioning: nil, at: NSPoint(x: 0, y: button.bounds.maxY + 4), in: button)
  }
  @objc private func quit() { NSApp.terminate(nil) }
  private func make(_ title: String, _ action: Selector, _ key: String = "") -> NSMenuItem {
    let item = NSMenuItem(title: title, action: action, keyEquivalent: key)
    item.target = self
    return item
  }
  @objc private func closeEditor() { editor.hide() }
  private func setupEditCommands() {
    let main = NSMenu()
    let appMenu = NSMenu(title: "轻写")
    appMenu.addItem(make("收起", #selector(closeEditor), "w"))
    appMenu.addItem(make("退出轻写", #selector(quit), "q"))
    let edit = NSMenu(title: "编辑")
    let undo = edit.addItem(withTitle: "撤销", action: Selector(("undo:")), keyEquivalent: "z")
    undo.keyEquivalentModifierMask = .command
    let redo = edit.addItem(withTitle: "重做", action: Selector(("redo:")), keyEquivalent: "Z")
    redo.keyEquivalentModifierMask = [.shift, .command]
    edit.addItem(.separator())
    edit.addItem(withTitle: "剪切", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
    edit.addItem(withTitle: "复制", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
    edit.addItem(withTitle: "粘贴", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
    edit.addItem(withTitle: "全选", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
    let find = edit.addItem(
      withTitle: "查找", action: #selector(NSTextView.performTextFinderAction(_:)), keyEquivalent: "f"
    )
    find.tag = NSTextFinder.Action.showFindInterface.rawValue
    editor.appendJSONActions(to:edit)
    for sub in [appMenu, edit] {
      let item = NSMenuItem()
      item.submenu = sub
      main.addItem(item)
    }
    NSApp.mainMenu = main
  }
}
let application = NSApplication.shared
let controller = Controller()
application.setActivationPolicy(.accessory)
application.delegate = controller
application.run()
