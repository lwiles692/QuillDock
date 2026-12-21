import AppKit

final class AppDelegate: NSObject, NSApplicationDelegate, NSPopoverDelegate {
  private var controller: PanelController!
  private var statusItem: NSStatusItem!
  private var hotkeys: HotkeyManager!
  private var recorderPopover: NSPopover?
  private var cleanedUp = false

  private static func draftFilePath() -> String {
    let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first!
    let dir = support.appendingPathComponent("QuillDock", isDirectory: true)
    try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    return dir.appendingPathComponent("session.draft").path
  }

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

    let draftPath: String? = CommandLine.arguments.contains("--self-test") ? nil : Self.draftFilePath()
    controller = PanelController(draftPath: draftPath)

    hotkeys = HotkeyManager()
    hotkeys.onToggle = { [weak self] in self?.toggle() }
    hotkeys.start()

    setupMainMenu()
    setupStatusBar()
    controller.shortcutButton.target = self
    controller.shortcutButton.action = #selector(openShortcutPopover)
    updateHotkeyLabel()

    if !CommandLine.arguments.contains("--background") || hotkeys.current == nil {
      controller.show()
    }

    #if CHECKS
      DispatchQueue.main.asyncAfter(deadline: .now() + 0.25) {
        runChecks(controller: self.controller, hotkeys: self.hotkeys)
      }
    #endif
  }

  func applicationWillTerminate(_ notification: Notification) {
    guard !cleanedUp, let controller = controller else { return }
    cleanedUp = true
    controller.editorView.releaseCore(cleanExit: true) // Explicit quit securely wipes crash draft!
  }

  func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
    controller?.show()
    return false
  }

  @objc private func reopen() { controller?.show() }

  @objc private func toggle() {
    if controller.panel.isKeyWindow && controller.panel.isVisible {
      controller.hide()
    } else {
      controller.show()
    }
  }

  private func setupStatusBar() {
    statusItem = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
    statusItem.button?.image = NSImage(
      systemSymbolName: "square.and.pencil", accessibilityDescription: "轻写")
    statusItem.button?.target = self
    statusItem.button?.action = #selector(statusClicked)
    statusItem.button?.sendAction(on: [.leftMouseUp, .rightMouseUp])
  }

  @objc private func statusClicked(_ sender: NSStatusBarButton) {
    if NSApp.currentEvent?.type == .rightMouseUp
      || NSApp.currentEvent?.modifierFlags.contains(.control) == true
    {
      let menu = NSMenu()
      menu.addItem(makeItem("显示或收起", #selector(toggle)))
      let sub = NSMenu()
      for (idx, preset) in HotkeyManager.presets.enumerated() {
        let item = makeItem(preset.displayTitle, #selector(pickPreset(_:)))
        item.tag = idx
        item.state = hotkeys.current == preset ? .on : .off
        sub.addItem(item)
      }
      menu.setSubmenu(sub, for: menu.addItem(withTitle: "呼出快捷键", action: nil, keyEquivalent: ""))
      menu.addItem(.separator())
      menu.addItem(makeItem("退出轻写", #selector(quit), "q"))
      menu.popUp(positioning: nil, at: NSPoint(x: 0, y: sender.bounds.maxY + 3), in: sender)
    } else {
      toggle()
    }
  }

  @objc private func pickPreset(_ item: NSMenuItem) {
    let preset = HotkeyManager.presets[item.tag]
    if hotkeys.register(preset) {
      updateHotkeyLabel()
    } else {
      let alert = NSAlert()
      alert.messageText = "该快捷键不可用，请换一个组合。"
      alert.runModal()
    }
  }

  @objc private func openShortcutPopover() {
    if let pop = recorderPopover, pop.isShown {
      pop.performClose(nil)
      return
    }
    let vc = HotkeyRecorderController(manager: hotkeys)
    vc.onChanged = { [weak self] in self?.updateHotkeyLabel() }
    let pop = NSPopover()
    pop.contentViewController = vc
    pop.behavior = .transient
    pop.delegate = self
    pop.show(relativeTo: controller.shortcutButton.bounds, of: controller.shortcutButton, preferredEdge: .maxY)
    recorderPopover = pop
  }

  private func updateHotkeyLabel() {
    controller.shortcutButton.title = " " + hotkeys.title + "  ⌄"
    statusItem.button?.toolTip = "轻写  \(hotkeys.title) · 右键打开菜单"
  }

  @objc private func closeEditor() { controller.handleEscapeOrClose() }
  @objc private func quit() { NSApp.terminate(nil) }
  @objc private func openFind() { controller.openFind(withReplace: false) }
  @objc private func openReplace() { controller.openFind(withReplace: true) }

  private func makeItem(_ title: String, _ action: Selector, _ key: String = "") -> NSMenuItem {
    let item = NSMenuItem(title: title, action: action, keyEquivalent: key)
    item.target = self
    return item
  }

  private func setupMainMenu() {
    let main = NSMenu()
    let appMenu = NSMenu(title: "轻写")
    appMenu.addItem(makeItem("收起", #selector(closeEditor), "w"))
    appMenu.addItem(makeItem("退出轻写", #selector(quit), "q"))

    let edit = NSMenu(title: "编辑")
    edit.addItem(withTitle: "撤销", action: #selector(EditorView.undo(_:)), keyEquivalent: "z")
    let redo = edit.addItem(withTitle: "重做", action: #selector(EditorView.redo(_:)), keyEquivalent: "Z")
    redo.keyEquivalentModifierMask = [.shift, .command]
    edit.addItem(.separator())
    edit.addItem(withTitle: "剪切", action: #selector(EditorView.cut(_:)), keyEquivalent: "x")
    edit.addItem(withTitle: "复制", action: #selector(EditorView.copy(_:)), keyEquivalent: "c")
    edit.addItem(withTitle: "粘贴", action: #selector(EditorView.paste(_:)), keyEquivalent: "v")
    edit.addItem(withTitle: "全选", action: #selector(EditorView.selectAll(_:)), keyEquivalent: "a")
    edit.addItem(.separator())
    edit.addItem(makeItem("查找…", #selector(openFind), "f"))
    let rep = makeItem("查找并替换…", #selector(openReplace), "f")
    rep.keyEquivalentModifierMask = [.option, .command]
    edit.addItem(rep)
    controller.appendFormatActions(to: edit)

    for sub in [appMenu, edit] {
      let item = NSMenuItem()
      item.submenu = sub
      main.addItem(item)
    }
    NSApp.mainMenu = main
  }
}
