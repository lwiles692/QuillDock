import AppKit

struct UpdateRelease {
  let latestVersion: String
  let releaseName: String
  let notes: String
  let htmlURL: URL
  let assetName: String?
  let assetURL: URL?
  let assetSize: UInt64
  let checksumsURL: URL?
  let isInstaller: Bool
}

enum UpdateUIState {
  case available(UpdateRelease)
  case fetchingChecksums(UpdateRelease)
  case downloading(UpdateRelease, written: Int64, expected: Int64)
  case verifying(UpdateRelease)
  case installing(UpdateRelease)
  case readyToRelaunch(UpdateRelease)
  case verifiedOpened(UpdateRelease)
  case failed(UpdateRelease, message: String)
}

final class UpdateManager: NSObject, URLSessionDownloadDelegate {
  private static let latestAPIURL = URL(
    string: "https://api.github.com/repos/lwiles692/QuillDock/releases/latest")!
  private static let fallbackReleasesURL = URL(
    string: "https://github.com/lwiles692/QuillDock/releases")!
  private static let maxChecksumsBytes = 256 * 1024

  private let autoCheckKey = "update_auto_check_enabled"
  private let lastCheckKey = "update_last_check_epoch"
  private let skippedVersionKey = "update_skipped_version"

  let currentVersion: String
  private let target: UInt8

  private(set) var availableUpdate: UpdateRelease?
  private(set) var isChecking = false
  private(set) var isDownloading = false

  var onStateChanged: (() -> Void)?
  var onStatusMessage: ((String, Bool, Bool) -> Void)?

  private struct ActiveDownloadMeta {
    let generation: UInt64
    let taskID: Int
    let release: UpdateRelease
    let assetName: String
    let expectedSHA256: String
  }

  private struct StagedUpdate {
    let release: UpdateRelease
    let stagedAppURL: URL
    let stageDirURL: URL
    let targetAppURL: URL
    let dmgURL: URL
  }

  private let metaLock = NSLock()
  private var lockedMeta: ActiveDownloadMeta?
  private var lockedLastProgressTime: TimeInterval = 0

  private var session: URLSession!
  private var downloadGeneration: UInt64 = 0
  private var activeChecksumsTask: URLSessionDataTask?
  private var activeDownloadTask: URLSessionDownloadTask?
  private var activeDownloadRelease: UpdateRelease?
  private var stagedUpdate: StagedUpdate?
  private var windowController: UpdateWindowController?

  var autoCheckEnabled: Bool {
    get {
      if UserDefaults.standard.object(forKey: autoCheckKey) == nil {
        return true
      }
      return UserDefaults.standard.bool(forKey: autoCheckKey)
    }
    set {
      UserDefaults.standard.set(newValue, forKey: autoCheckKey)
      onStateChanged?()
    }
  }

  private var lastCheckEpoch: UInt64 {
    get {
      guard let obj = UserDefaults.standard.object(forKey: lastCheckKey) else { return 0 }
      if let n = obj as? NSNumber { return n.uint64Value }
      return 0
    }
    set {
      UserDefaults.standard.set(NSNumber(value: newValue), forKey: lastCheckKey)
    }
  }

  private var skippedVersion: String? {
    get { UserDefaults.standard.string(forKey: skippedVersionKey) }
    set {
      if let v = newValue, !v.isEmpty {
        UserDefaults.standard.set(v, forKey: skippedVersionKey)
      } else {
        UserDefaults.standard.removeObject(forKey: skippedVersionKey)
      }
    }
  }

  override init() {
    self.currentVersion =
      (Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String)?
      .trimmingCharacters(in: .whitespacesAndNewlines) ?? "2.1.2"
    #if arch(arm64)
      self.target = UInt8(QD_UPDATE_TARGET_MAC_ARM64)
    #else
      self.target = UInt8(QD_UPDATE_TARGET_MAC_X64)
    #endif
    super.init()
    let config = URLSessionConfiguration.ephemeral
    config.timeoutIntervalForRequest = 20
    config.timeoutIntervalForResource = 180
    config.waitsForConnectivity = false
    self.session = URLSession(configuration: config, delegate: self, delegateQueue: nil)
    #if !CHECKS
      if !CommandLine.arguments.contains("--self-test") {
        DispatchQueue.global(qos: .utility).async { [weak self] in
          self?.cleanupStalePartFiles()
        }
      }
    #endif
  }

  deinit {
    session?.invalidateAndCancel()
  }

  func scheduleStartupCheckIfNeeded() {
    guard autoCheckEnabled else { return }
    let now = UInt64(max(0, Date().timeIntervalSince1970))
    guard qd_update_should_auto_check(lastCheckEpoch, now) else { return }
    DispatchQueue.main.asyncAfter(deadline: .now() + 3.0) { [weak self] in
      guard let self = self, self.autoCheckEnabled else { return }
      self.checkForUpdates(manual: false)
    }
  }

  func checkForUpdates(manual: Bool) {
    if isDownloading {
      if manual {
        presentUpdateWindow()
      }
      return
    }
    if isChecking {
      if manual {
        onStatusMessage?("正在检查更新…", false, true)
      }
      return
    }
    isChecking = true
    onStateChanged?()

    var req = URLRequest(url: Self.latestAPIURL)
    req.setValue("application/vnd.github+json", forHTTPHeaderField: "Accept")
    req.setValue("2022-11-28", forHTTPHeaderField: "X-GitHub-Api-Version")
    req.setValue("QuillDock/\(currentVersion)", forHTTPHeaderField: "User-Agent")

    let task = session.dataTask(with: req) { [weak self] data, response, error in
      guard let self = self else { return }
      DispatchQueue.main.async {
        self.handleCheckResponse(manual: manual, data: data, response: response, error: error)
      }
    }
    task.resume()
  }

  private func handleCheckResponse(
    manual: Bool, data: Data?, response: URLResponse?, error: Error?
  ) {
    isChecking = false
    defer { onStateChanged?() }

    if let error = error {
      if manual {
        showCheckErrorAlert("无法连接到更新服务器：\(error.localizedDescription)")
      }
      return
    }
    guard let http = response as? HTTPURLResponse else {
      if manual {
        showCheckErrorAlert("更新服务器返回了无效响应。")
      }
      return
    }
    switch http.statusCode {
    case 200:
      break
    case 403, 429:
      if manual {
        showCheckErrorAlert("GitHub API 请求频率受限，请稍后再试或直接前往发布页。")
      }
      return
    case 404:
      if manual {
        showCheckErrorAlert("未找到正式发布版本，请稍后再试。")
      }
      return
    default:
      if manual {
        showCheckErrorAlert("检查更新失败（HTTP \(http.statusCode)）。")
      }
      return
    }
    guard let data = data, !data.isEmpty else {
      if manual {
        showCheckErrorAlert("更新服务器返回了空内容。")
      }
      return
    }

    var info = QdUpdateInfo()
    let parsedOK: Bool = data.withUnsafeBytes { raw in
      guard let ptr = raw.bindMemory(to: CChar.self).baseAddress else { return false }
      return currentVersion.withCString { cur in
        qd_update_parse_release(ptr, data.count, cur, target, &info)
      }
    }
    defer { qd_update_info_free(&info) }

    if !parsedOK || Int(info.status) == QD_UPDATE_STATUS_ERROR {
      let msg =
        info.error_message.map { String(cString: $0) } ?? "解析更新信息失败。"
      if manual {
        showCheckErrorAlert(msg)
      }
      return
    }

    lastCheckEpoch = UInt64(max(0, Date().timeIntervalSince1970))

    if Int(info.status) == QD_UPDATE_STATUS_UP_TO_DATE {
      availableUpdate = nil
      if manual {
        showUpToDateAlert()
      }
      return
    }

    let latest = info.latest_version.map { String(cString: $0) } ?? ""
    let releaseName = info.release_name.map { String(cString: $0) } ?? "v\(latest)"
    let notes = info.notes.map { String(cString: $0) } ?? ""
    let htmlStr = info.html_url.map { String(cString: $0) } ?? Self.fallbackReleasesURL.absoluteString
    let htmlURL = URL(string: htmlStr) ?? Self.fallbackReleasesURL
    let assetName = info.asset_name.map { String(cString: $0) }
    let assetURL = info.asset_url.flatMap { URL(string: String(cString: $0)) }
    let checksumsURL = info.checksums_url.flatMap { URL(string: String(cString: $0)) }

    let release = UpdateRelease(
      latestVersion: latest,
      releaseName: releaseName,
      notes: notes,
      htmlURL: htmlURL,
      assetName: assetName,
      assetURL: assetURL,
      assetSize: info.asset_size,
      checksumsURL: checksumsURL,
      isInstaller: info.is_installer)

    if !manual && skippedVersion == release.latestVersion {
      return
    }
    availableUpdate = release
    if manual {
      skippedVersion = nil
      presentUpdateWindow()
    }
  }

  func presentUpdateWindow() {
    guard let release = stagedUpdate?.release ?? availableUpdate ?? activeDownloadRelease else { return }
    NSApp.activate(ignoringOtherApps: true)
    let wc: UpdateWindowController
    if let existing = windowController {
      wc = existing
    } else {
      wc = UpdateWindowController(currentVersion: currentVersion)
      wc.onDownload = { [weak self] rel in self?.startDownloadAndVerify(for: rel) }
      wc.onCancel = { [weak self] in self?.cancelDownload() }
      wc.onOpenReleasePage = { rel in NSWorkspace.shared.open(rel.htmlURL) }
      wc.onSkip = { [weak self] rel in
        guard let self = self else { return }
        self.skippedVersion = rel.latestVersion
        self.availableUpdate = nil
        self.clearStagedUpdate()
        self.onStateChanged?()
        self.windowController?.close()
      }
      wc.onInstallAndRelaunch = { [weak self] in self?.applyStagedUpdateAndRelaunch() }
      wc.onQuitApp = { NSApp.terminate(nil) }
      windowController = wc
    }
    if let staged = stagedUpdate {
      wc.render(state: .readyToRelaunch(staged.release))
    } else if !isDownloading {
      wc.render(state: .available(release))
    }
    wc.presentCentered()
  }

  func startDownloadAndVerify(for release: UpdateRelease) {
    guard !isDownloading else { return }
    guard
      let assetName = release.assetName,
      let assetURL = release.assetURL,
      let checksumsURL = release.checksumsURL
    else {
      windowController?.render(
        state: .failed(release, message: "当前版本缺少安装包或 SHA256SUMS.txt 校验文件，请前往发布页手动下载。"))
      return
    }
    guard
      assetURL.absoluteString.withCString({ qd_update_is_trusted_url($0) }),
      checksumsURL.absoluteString.withCString({ qd_update_is_trusted_url($0) })
    else {
      windowController?.render(
        state: .failed(release, message: "下载链接不在受信任域名范围内，已中止下载。"))
      return
    }

    downloadGeneration &+= 1
    let gen = downloadGeneration
    isDownloading = true
    clearStagedUpdate()
    activeDownloadRelease = release
    activeChecksumsTask = nil
    activeDownloadTask = nil
    metaLock.lock()
    lockedMeta = nil
    lockedLastProgressTime = 0
    metaLock.unlock()
    DispatchQueue.global(qos: .utility).async { [weak self] in
      self?.cleanupStalePartFiles(keepingGeneration: gen)
    }
    onStateChanged?()
    windowController?.render(state: .fetchingChecksums(release))

    var req = URLRequest(url: checksumsURL)
    req.setValue("QuillDock/\(currentVersion)", forHTTPHeaderField: "User-Agent")

    let task = session.dataTask(with: req) { [weak self] data, response, error in
      guard let self = self else { return }
      DispatchQueue.main.async {
        guard self.isDownloading, self.downloadGeneration == gen else {
          return
        }
        self.activeChecksumsTask = nil
        if let error = error {
          self.finishDownloadFailure(gen, release, "无法下载校验文件 SHA256SUMS.txt：\(error.localizedDescription)")
          return
        }
        guard let http = response as? HTTPURLResponse, http.statusCode == 200 else {
          let code = (response as? HTTPURLResponse)?.statusCode ?? 0
          self.finishDownloadFailure(gen, release, "下载校验文件 SHA256SUMS.txt 失败（HTTP \(code)）。")
          return
        }
        guard let data = data, !data.isEmpty, data.count <= Self.maxChecksumsBytes else {
          self.finishDownloadFailure(gen, release, "校验文件 SHA256SUMS.txt 大小异常。")
          return
        }
        var outLen = 0
        let hashPtr: UnsafeMutablePointer<CChar>? = data.withUnsafeBytes { raw in
          guard let ptr = raw.bindMemory(to: CChar.self).baseAddress else { return nil }
          return assetName.withCString { name in
            qd_update_lookup_sha256(ptr, data.count, name, &outLen)
          }
        }
        guard let hashPtr = hashPtr else {
          self.finishDownloadFailure(gen, release, "SHA256SUMS.txt 中未找到 \(assetName) 的校验值，已中止下载。")
          return
        }
        let expected = String(decoding: UnsafeRawBufferPointer(start: hashPtr, count: outLen), as: UTF8.self)
        qd_string_free(hashPtr, outLen)

        var dlReq = URLRequest(url: assetURL)
        dlReq.setValue("QuillDock/\(self.currentVersion)", forHTTPHeaderField: "User-Agent")
        let dlTask = self.session.downloadTask(with: dlReq)
        self.activeDownloadTask = dlTask
        self.metaLock.lock()
        self.lockedMeta = ActiveDownloadMeta(
          generation: gen,
          taskID: dlTask.taskIdentifier,
          release: release,
          assetName: assetName,
          expectedSHA256: expected)
        self.lockedLastProgressTime = 0
        self.metaLock.unlock()
        self.windowController?.render(
          state: .downloading(release, written: 0, expected: Int64(release.assetSize)))
        dlTask.resume()
      }
    }
    activeChecksumsTask = task
    task.resume()
  }

  func cancelDownload() {
    guard isDownloading else { return }
    let release = activeDownloadRelease
    downloadGeneration &+= 1
    let checksumsTask = activeChecksumsTask
    let dlTask = activeDownloadTask
    activeChecksumsTask = nil
    activeDownloadTask = nil
    activeDownloadRelease = nil
    isDownloading = false
    metaLock.lock()
    lockedMeta = nil
    lockedLastProgressTime = 0
    metaLock.unlock()
    checksumsTask?.cancel()
    dlTask?.cancel()
    onStateChanged?()
    if let release = release {
      windowController?.render(state: .available(release))
    }
  }

  private func finishDownloadFailure(_ generation: UInt64, _ release: UpdateRelease, _ message: String) {
    guard isDownloading, downloadGeneration == generation else { return }
    activeChecksumsTask = nil
    activeDownloadTask = nil
    activeDownloadRelease = nil
    isDownloading = false
    metaLock.lock()
    lockedMeta = nil
    lockedLastProgressTime = 0
    metaLock.unlock()
    onStateChanged?()
    windowController?.render(state: .failed(release, message: message))
  }

  private func updatesCacheDirectory() -> URL? {
    guard let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first
    else { return nil }
    let dir = caches.appendingPathComponent("QuillDock/Updates", isDirectory: true)
    try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    return dir
  }

  private func cleanupStalePartFiles(
    keepingGeneration: UInt64? = nil, keepingStageDirName: String? = nil
  ) {
    guard let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first
    else { return }
    let dir = caches.appendingPathComponent("QuillDock/Updates", isDirectory: true)
    let fm = FileManager.default
    guard fm.fileExists(atPath: dir.path),
      let entries = try? fm.contentsOfDirectory(
        at: dir, includingPropertiesForKeys: nil, options: [])
    else { return }
    let keepSuffix = keepingGeneration.map { ".part.\($0)" }
    for url in entries {
      let name = url.lastPathComponent
      if name.contains(".part.") {
        if let keepSuffix = keepSuffix, name.hasSuffix(keepSuffix) {
          continue
        }
        try? fm.removeItem(at: url)
      } else if name.hasPrefix("mount-") || name.hasPrefix("staged-") {
        if let activeStage = keepingStageDirName, name == activeStage {
          continue
        }
        try? fm.removeItem(at: url)
      }
    }
  }

  private func clearStagedUpdate() {
    if let staged = stagedUpdate {
      stagedUpdate = nil
      try? FileManager.default.removeItem(at: staged.stageDirURL)
    }
  }

  private func runProcess(_ executable: String, arguments: [String]) -> Int32 {
    let proc = Process()
    proc.executableURL = URL(fileURLWithPath: executable)
    proc.arguments = arguments
    proc.standardInput = FileHandle.nullDevice
    proc.standardOutput = FileHandle.nullDevice
    proc.standardError = FileHandle.nullDevice
    do {
      try proc.run()
      proc.waitUntilExit()
      return proc.terminationStatus
    } catch {
      return -1
    }
  }

  private func resolveInstallTarget() -> URL? {
    let bundleURL = Bundle.main.bundleURL.standardizedFileURL
    guard bundleURL.pathExtension == "app" else { return nil }
    let fm = FileManager.default
    if bundleURL.path.contains("/AppTranslocation/") {
      let appsDir = URL(fileURLWithPath: "/Applications", isDirectory: true)
      guard fm.isWritableFile(atPath: appsDir.path) else { return nil }
      let target = appsDir.appendingPathComponent("QuillDock.app")
      if fm.fileExists(atPath: target.path) && !fm.isWritableFile(atPath: target.path) {
        return nil
      }
      return target
    }
    let parentDir = bundleURL.deletingLastPathComponent()
    guard fm.isWritableFile(atPath: parentDir.path),
      fm.isWritableFile(atPath: bundleURL.path)
    else {
      return nil
    }
    return bundleURL
  }

  private func stageAppFromDMG(dmgURL: URL, cacheDir: URL, targetApp: URL, release: UpdateRelease)
    -> StagedUpdate?
  {
    let fm = FileManager.default
    let id = UUID().uuidString
    let mountDir = cacheDir.appendingPathComponent("mount-\(id)", isDirectory: true)
    let stageDir = cacheDir.appendingPathComponent("staged-\(id)", isDirectory: true)
    do {
      try fm.createDirectory(at: mountDir, withIntermediateDirectories: true)
      try fm.createDirectory(at: stageDir, withIntermediateDirectories: true)
    } catch {
      try? fm.removeItem(at: mountDir)
      try? fm.removeItem(at: stageDir)
      return nil
    }

    let attachStatus = runProcess(
      "/usr/bin/hdiutil",
      arguments: [
        "attach", dmgURL.path,
        "-nobrowse", "-readonly", "-noverify",
        "-mountpoint", mountDir.path,
      ])
    guard attachStatus == 0 else {
      try? fm.removeItem(at: mountDir)
      try? fm.removeItem(at: stageDir)
      return nil
    }

    defer {
      _ = runProcess("/usr/bin/hdiutil", arguments: ["detach", mountDir.path, "-force"])
      try? fm.removeItem(at: mountDir)
    }

    let preferredApp = mountDir.appendingPathComponent("QuillDock.app")
    let sourceApp: URL
    if fm.fileExists(atPath: preferredApp.path) {
      sourceApp = preferredApp
    } else if let found = (try? fm.contentsOfDirectory(
      at: mountDir, includingPropertiesForKeys: nil, options: [.skipsHiddenFiles]
    ))?.first(where: { $0.pathExtension == "app" }) {
      sourceApp = found
    } else {
      try? fm.removeItem(at: stageDir)
      return nil
    }

    let infoPlistURL = sourceApp.appendingPathComponent("Contents/Info.plist")
    let execURL = sourceApp.appendingPathComponent("Contents/MacOS/QuillDock")
    guard fm.isExecutableFile(atPath: execURL.path),
      let plist = NSDictionary(contentsOf: infoPlistURL),
      (plist["CFBundleIdentifier"] as? String) == "local.quilldock.editor"
    else {
      try? fm.removeItem(at: stageDir)
      return nil
    }

    let stagedApp = stageDir.appendingPathComponent(targetApp.lastPathComponent)
    let dittoStatus = runProcess("/usr/bin/ditto", arguments: [sourceApp.path, stagedApp.path])
    guard dittoStatus == 0 else {
      try? fm.removeItem(at: stageDir)
      return nil
    }
    _ = runProcess("/usr/bin/xattr", arguments: ["-dr", "com.apple.quarantine", stagedApp.path])

    return StagedUpdate(
      release: release,
      stagedAppURL: stagedApp,
      stageDirURL: stageDir,
      targetAppURL: targetApp,
      dmgURL: dmgURL)
  }

  func applyStagedUpdateAndRelaunch() {
    guard let staged = stagedUpdate else { return }
    let pid = ProcessInfo.processInfo.processIdentifier
    let script = """
      PID="$1"
      STAGED_APP="$2"
      TARGET_APP="$3"
      STAGE_DIR="$4"
      DMG_FILE="$5"
      BACKUP_APP="${TARGET_APP}.backup.${PID}"

      i=0
      while kill -0 "$PID" 2>/dev/null; do
        sleep 0.1
        i=$((i + 1))
        if [ "$i" -ge 100 ]; then
          break
        fi
      done
      sleep 0.2

      rm -rf "$BACKUP_APP"
      if [ -e "$TARGET_APP" ]; then
        mv "$TARGET_APP" "$BACKUP_APP" || exit 1
      fi

      if mv "$STAGED_APP" "$TARGET_APP" 2>/dev/null; then
        rm -rf "$BACKUP_APP"
      elif /usr/bin/ditto "$STAGED_APP" "$TARGET_APP"; then
        rm -rf "$BACKUP_APP"
      else
        if [ -e "$BACKUP_APP" ]; then
          mv "$BACKUP_APP" "$TARGET_APP"
        fi
        exit 1
      fi

      /usr/bin/xattr -dr com.apple.quarantine "$TARGET_APP" 2>/dev/null || true
      rm -rf "$STAGE_DIR" "$DMG_FILE"
      /usr/bin/open -n "$TARGET_APP"
      """

    let proc = Process()
    proc.executableURL = URL(fileURLWithPath: "/bin/sh")
    proc.arguments = [
      "-c", script, "quilldock-updater",
      String(pid),
      staged.stagedAppURL.path,
      staged.targetAppURL.path,
      staged.stageDirURL.path,
      staged.dmgURL.path,
    ]
    proc.standardInput = FileHandle.nullDevice
    proc.standardOutput = FileHandle.nullDevice
    proc.standardError = FileHandle.nullDevice
    do {
      try proc.run()
      stagedUpdate = nil
      availableUpdate = nil
      onStateChanged?()
      NSApp.terminate(nil)
    } catch {
      NSWorkspace.shared.open(staged.dmgURL)
      clearStagedUpdate()
      windowController?.render(state: .verifiedOpened(staged.release))
    }
  }

  // MARK: - URLSessionTaskDelegate & URLSessionDownloadDelegate

  func urlSession(
    _ session: URLSession,
    task: URLSessionTask,
    willPerformHTTPRedirection response: HTTPURLResponse,
    newRequest request: URLRequest,
    completionHandler: @escaping (URLRequest?) -> Void
  ) {
    guard let urlString = request.url?.absoluteString else {
      completionHandler(nil)
      return
    }
    let trusted = urlString.withCString { qd_update_is_trusted_url($0) }
    completionHandler(trusted ? request : nil)
  }

  func urlSession(
    _ session: URLSession,
    downloadTask: URLSessionDownloadTask,
    didWriteData bytesWritten: Int64,
    totalBytesWritten: Int64,
    totalBytesExpectedToWrite: Int64
  ) {
    let now = ProcessInfo.processInfo.systemUptime
    metaLock.lock()
    guard let meta = lockedMeta, meta.taskID == downloadTask.taskIdentifier else {
      metaLock.unlock()
      return
    }
    if now - lockedLastProgressTime < 0.08 && totalBytesWritten != totalBytesExpectedToWrite {
      metaLock.unlock()
      return
    }
    lockedLastProgressTime = now
    let gen = meta.generation
    let release = meta.release
    metaLock.unlock()

    DispatchQueue.main.async { [weak self] in
      guard let self = self,
        self.isDownloading,
        self.downloadGeneration == gen,
        self.activeDownloadTask?.taskIdentifier == downloadTask.taskIdentifier
      else {
        return
      }
      let expected = totalBytesExpectedToWrite > 0 ? totalBytesExpectedToWrite : Int64(release.assetSize)
      self.windowController?.render(
        state: .downloading(release, written: totalBytesWritten, expected: expected))
    }
  }

  func urlSession(
    _ session: URLSession,
    downloadTask: URLSessionDownloadTask,
    didFinishDownloadingTo location: URL
  ) {
    metaLock.lock()
    guard let meta = lockedMeta, meta.taskID == downloadTask.taskIdentifier else {
      metaLock.unlock()
      return
    }
    metaLock.unlock()

    guard let cacheDir = updatesCacheDirectory() else {
      DispatchQueue.main.async { [weak self] in
        self?.finishDownloadFailure(meta.generation, meta.release, "无法创建更新缓存目录，请重试。")
      }
      return
    }

    let httpCode = (downloadTask.response as? HTTPURLResponse)?.statusCode ?? 0
    if httpCode != 200 {
      DispatchQueue.main.async { [weak self] in
        self?.finishDownloadFailure(meta.generation, meta.release, "安装包下载失败（HTTP \(httpCode)）。")
      }
      return
    }

    // Move out of URLSession's ephemeral location before returning, keeping it staged until verified.
    let stagedURL = cacheDir.appendingPathComponent(".\(meta.assetName).part.\(meta.generation)")
    let destURL = cacheDir.appendingPathComponent(meta.assetName)
    let fm = FileManager.default
    do {
      if fm.fileExists(atPath: stagedURL.path) {
        try fm.removeItem(at: stagedURL)
      }
      try fm.moveItem(at: location, to: stagedURL)
    } catch {
      DispatchQueue.main.async { [weak self] in
        self?.finishDownloadFailure(meta.generation, meta.release, "保存安装包失败：\(error.localizedDescription)")
      }
      return
    }

    DispatchQueue.main.async { [weak self] in
      guard let self = self, self.isDownloading, self.downloadGeneration == meta.generation else {
        return
      }
      self.windowController?.render(state: .verifying(meta.release))
    }

    let verifyRes = stagedURL.path.withCString { pathPtr in
      meta.expectedSHA256.withCString { hexPtr in
        qd_update_verify_file_sha256(pathPtr, hexPtr)
      }
    }

    if verifyRes != 1 {
      try? fm.removeItem(at: stagedURL)
      DispatchQueue.main.async { [weak self] in
        self?.finishDownloadFailure(meta.generation, meta.release, "SHA-256 校验失败，已删除异常安装包。")
      }
      return
    }

    do {
      if fm.fileExists(atPath: destURL.path) {
        try fm.removeItem(at: destURL)
      }
      try fm.moveItem(at: stagedURL, to: destURL)
    } catch {
      try? fm.removeItem(at: stagedURL)
      DispatchQueue.main.async { [weak self] in
        self?.finishDownloadFailure(meta.generation, meta.release, "保存安装包失败：\(error.localizedDescription)")
      }
      return
    }

    DispatchQueue.main.async { [weak self] in
      guard let self = self, self.isDownloading, self.downloadGeneration == meta.generation else {
        return
      }
      self.windowController?.render(state: .installing(meta.release))
    }

    let staged: StagedUpdate?
    if let targetApp = resolveInstallTarget() {
      staged = stageAppFromDMG(
        dmgURL: destURL, cacheDir: cacheDir, targetApp: targetApp, release: meta.release)
    } else {
      staged = nil
    }

    DispatchQueue.main.async { [weak self] in
      guard let self = self, self.isDownloading, self.downloadGeneration == meta.generation else {
        if let s = staged {
          try? fm.removeItem(at: s.stageDirURL)
        }
        return
      }
      self.activeChecksumsTask = nil
      self.activeDownloadTask = nil
      self.activeDownloadRelease = nil
      self.isDownloading = false
      self.metaLock.lock()
      self.lockedMeta = nil
      self.lockedLastProgressTime = 0
      self.metaLock.unlock()

      if let staged = staged {
        self.stagedUpdate = staged
        self.availableUpdate = meta.release
        self.onStateChanged?()
        self.windowController?.render(state: .readyToRelaunch(meta.release))
      } else {
        self.availableUpdate = nil
        self.onStateChanged?()
        NSWorkspace.shared.open(destURL)
        self.windowController?.render(state: .verifiedOpened(meta.release))
      }
    }
  }

  func urlSession(
    _ session: URLSession,
    task: URLSessionTask,
    didCompleteWithError error: Error?
  ) {
    guard let error = error else { return }
    let nsErr = error as NSError
    if nsErr.domain == NSURLErrorDomain && nsErr.code == NSURLErrorCancelled {
      return
    }
    DispatchQueue.main.async { [weak self] in
      guard let self = self, self.isDownloading, task === self.activeDownloadTask,
        let release = self.activeDownloadRelease
      else { return }
      self.finishDownloadFailure(self.downloadGeneration, release, "安装包下载中断：\(error.localizedDescription)")
    }
  }

  // MARK: - Alerts

  private func showUpToDateAlert() {
    NSApp.activate(ignoringOtherApps: true)
    let alert = NSAlert()
    alert.alertStyle = .informational
    alert.messageText = "当前已是最新版本"
    alert.informativeText = "轻写 v\(currentVersion) 已是最新正式版本。"
    alert.addButton(withTitle: "好")
    alert.runModal()
  }

  private func showCheckErrorAlert(_ message: String) {
    NSApp.activate(ignoringOtherApps: true)
    let alert = NSAlert()
    alert.alertStyle = .warning
    alert.messageText = "检查更新失败"
    alert.informativeText = message
    alert.addButton(withTitle: "好")
    alert.addButton(withTitle: "前往发布页")
    if alert.runModal() == .alertSecondButtonReturn {
      NSWorkspace.shared.open(Self.fallbackReleasesURL)
    }
  }
}

final class UpdateWindowController: NSWindowController {
  private let currentVersion: String
  private var currentRelease: UpdateRelease?

  var onDownload: ((UpdateRelease) -> Void)?
  var onCancel: (() -> Void)?
  var onOpenReleasePage: ((UpdateRelease) -> Void)?
  var onSkip: ((UpdateRelease) -> Void)?
  var onInstallAndRelaunch: (() -> Void)?
  var onQuitApp: (() -> Void)?

  private let titleLabel = NSTextField(labelWithString: "")
  private let subtitleLabel = NSTextField(labelWithString: "")
  private let notesView = NSTextView()
  private let progressBar = NSProgressIndicator()
  private let progressLabel = NSTextField(labelWithString: "")
  private let primaryButton = NSButton(title: "", target: nil, action: nil)
  private let secondaryButton = NSButton(title: "", target: nil, action: nil)
  private let skipButton = NSButton(title: "跳过此版本", target: nil, action: nil)
  private let pageButton = NSButton(title: "前往发布页", target: nil, action: nil)

  private enum PrimaryAction {
    case download
    case installAndRelaunch
    case quit
    case retry
    case close
  }
  private var primaryAction: PrimaryAction = .download
  private var secondaryCancels = false

  init(currentVersion: String) {
    self.currentVersion = currentVersion
    let panel = NSPanel(
      contentRect: NSRect(x: 0, y: 0, width: 456, height: 326),
      styleMask: [.titled, .closable],
      backing: .buffered,
      defer: false)
    panel.title = "软件更新"
    panel.isFloatingPanel = true
    panel.hidesOnDeactivate = false
    panel.isReleasedWhenClosed = false
    panel.level = .floating
    panel.collectionBehavior = [.moveToActiveSpace, .fullScreenAuxiliary]
    super.init(window: panel)
    setupUI(in: panel.contentView!)
  }

  required init?(coder: NSCoder) { fatalError("unsupported") }

  private func setupUI(in root: NSView) {
    let iconView = NSImageView()
    iconView.image = NSApp.applicationIconImage
    iconView.imageScaling = .scaleProportionallyUpOrDown

    titleLabel.font = .systemFont(ofSize: 15, weight: .semibold)
    titleLabel.textColor = .labelColor

    subtitleLabel.font = .systemFont(ofSize: 12, weight: .regular)
    subtitleLabel.textColor = .secondaryLabelColor

    let notesScroll = NSScrollView()
    notesScroll.hasVerticalScroller = true
    notesScroll.autohidesScrollers = true
    notesScroll.borderType = .bezelBorder
    notesView.isEditable = false
    notesView.isSelectable = true
    notesView.font = .systemFont(ofSize: 12)
    notesView.textContainerInset = NSSize(width: 8, height: 8)
    notesView.backgroundColor = .textBackgroundColor
    notesView.textColor = .labelColor
    notesView.autoresizingMask = [.width]
    notesScroll.documentView = notesView

    progressBar.style = .bar
    progressBar.isIndeterminate = false
    progressBar.minValue = 0
    progressBar.maxValue = 1
    progressBar.isHidden = true

    progressLabel.font = .systemFont(ofSize: 11, weight: .medium)
    progressLabel.textColor = .secondaryLabelColor
    progressLabel.isHidden = true

    primaryButton.bezelStyle = .rounded
    primaryButton.keyEquivalent = "\r"
    primaryButton.target = self
    primaryButton.action = #selector(primaryClicked)

    secondaryButton.bezelStyle = .rounded
    secondaryButton.target = self
    secondaryButton.action = #selector(secondaryClicked)

    skipButton.bezelStyle = .rounded
    skipButton.target = self
    skipButton.action = #selector(skipClicked)

    pageButton.bezelStyle = .rounded
    pageButton.target = self
    pageButton.action = #selector(openPageClicked)

    for v in [
      iconView, titleLabel, subtitleLabel, notesScroll, progressBar, progressLabel,
      skipButton, pageButton, secondaryButton, primaryButton,
    ] as [NSView] {
      v.translatesAutoresizingMaskIntoConstraints = false
      root.addSubview(v)
    }

    NSLayoutConstraint.activate([
      iconView.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 20),
      iconView.topAnchor.constraint(equalTo: root.topAnchor, constant: 18),
      iconView.widthAnchor.constraint(equalToConstant: 48),
      iconView.heightAnchor.constraint(equalToConstant: 48),

      titleLabel.leadingAnchor.constraint(equalTo: iconView.trailingAnchor, constant: 14),
      titleLabel.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -20),
      titleLabel.topAnchor.constraint(equalTo: root.topAnchor, constant: 22),

      subtitleLabel.leadingAnchor.constraint(equalTo: titleLabel.leadingAnchor),
      subtitleLabel.trailingAnchor.constraint(equalTo: titleLabel.trailingAnchor),
      subtitleLabel.topAnchor.constraint(equalTo: titleLabel.bottomAnchor, constant: 4),

      notesScroll.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 20),
      notesScroll.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -20),
      notesScroll.topAnchor.constraint(equalTo: iconView.bottomAnchor, constant: 14),
      notesScroll.bottomAnchor.constraint(equalTo: progressBar.topAnchor, constant: -10),

      progressBar.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 20),
      progressBar.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -20),
      progressBar.bottomAnchor.constraint(equalTo: progressLabel.topAnchor, constant: -4),

      progressLabel.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 20),
      progressLabel.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -20),
      progressLabel.bottomAnchor.constraint(equalTo: primaryButton.topAnchor, constant: -12),

      skipButton.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 20),
      skipButton.centerYAnchor.constraint(equalTo: primaryButton.centerYAnchor),

      pageButton.leadingAnchor.constraint(equalTo: skipButton.trailingAnchor, constant: 8),
      pageButton.centerYAnchor.constraint(equalTo: primaryButton.centerYAnchor),

      primaryButton.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -20),
      primaryButton.bottomAnchor.constraint(equalTo: root.bottomAnchor, constant: -16),

      secondaryButton.trailingAnchor.constraint(equalTo: primaryButton.leadingAnchor, constant: -8),
      secondaryButton.centerYAnchor.constraint(equalTo: primaryButton.centerYAnchor),
    ])
  }

  private func formatBytes(_ bytes: UInt64) -> String {
    let formatter = ByteCountFormatter()
    formatter.countStyle = .file
    return formatter.string(fromByteCount: Int64(bytes))
  }

  func presentCentered() {
    guard let win = window else { return }
    let mouse = NSEvent.mouseLocation
    let screen = NSScreen.screens.first(where: { NSMouseInRect(mouse, $0.frame, false) }) ?? NSScreen.main
    if let visible = screen?.visibleFrame {
      let x = visible.midX - win.frame.width * 0.5
      let y = visible.midY - win.frame.height * 0.5 + visible.height * 0.05
      win.setFrameOrigin(NSPoint(x: x, y: y))
    } else {
      win.center()
    }
    win.makeKeyAndOrderFront(nil)
  }

  func render(state: UpdateUIState) {
    let release: UpdateRelease
    switch state {
    case .available(let r), .fetchingChecksums(let r), .downloading(let r, _, _),
      .verifying(let r), .installing(let r), .readyToRelaunch(let r),
      .verifiedOpened(let r), .failed(let r, _):
      release = r
    }
    currentRelease = release

    titleLabel.stringValue = "发现轻写新版本 v\(release.latestVersion)"
    let sizeText = release.assetSize > 0 ? " · 大小 \(formatBytes(release.assetSize))" : ""
    subtitleLabel.stringValue = "当前版本 v\(currentVersion)\(sizeText)"
    notesView.string = release.notes.isEmpty ? "（此版本未填写更新说明）" : release.notes

    switch state {
    case .available:
      progressBar.stopAnimation(nil)
      progressBar.isHidden = true
      progressLabel.isHidden = true
      skipButton.isHidden = false
      pageButton.isHidden = false
      secondaryButton.isHidden = false
      secondaryButton.title = "稍后提醒"
      secondaryCancels = false
      if release.assetURL != nil && release.checksumsURL != nil {
        primaryButton.title = "下载并更新"
        primaryButton.isEnabled = true
        primaryAction = .download
      } else {
        primaryButton.title = "关闭"
        primaryButton.isEnabled = true
        primaryAction = .close
      }

    case .fetchingChecksums:
      progressBar.isHidden = false
      progressBar.isIndeterminate = true
      progressBar.startAnimation(nil)
      progressLabel.isHidden = false
      progressLabel.textColor = .secondaryLabelColor
      progressLabel.stringValue = "正在获取 SHA256SUMS.txt 校验信息…"
      skipButton.isHidden = true
      pageButton.isHidden = false
      secondaryButton.isHidden = false
      secondaryButton.title = "取消"
      secondaryCancels = true
      primaryButton.title = "准备中…"
      primaryButton.isEnabled = false
      primaryAction = .download

    case .downloading(_, let written, let expected):
      progressBar.isHidden = false
      if expected > 0 {
        progressBar.stopAnimation(nil)
        progressBar.isIndeterminate = false
        let ratio = min(1.0, max(0.0, Double(written) / Double(expected)))
        progressBar.doubleValue = ratio
        let pct = Int((ratio * 100.0).rounded())
        progressLabel.stringValue =
          "正在下载：\(formatBytes(UInt64(max(0, written)))) / \(formatBytes(UInt64(expected)))（\(pct)%）"
      } else {
        progressBar.isIndeterminate = true
        progressBar.startAnimation(nil)
        progressLabel.stringValue = "正在下载：\(formatBytes(UInt64(max(0, written))))…"
      }
      progressLabel.isHidden = false
      progressLabel.textColor = .secondaryLabelColor
      skipButton.isHidden = true
      pageButton.isHidden = false
      secondaryButton.isHidden = false
      secondaryButton.title = "取消"
      secondaryCancels = true
      primaryButton.title = "下载中…"
      primaryButton.isEnabled = false
      primaryAction = .download

    case .verifying:
      progressBar.isHidden = false
      progressBar.isIndeterminate = true
      progressBar.startAnimation(nil)
      progressLabel.isHidden = false
      progressLabel.textColor = .secondaryLabelColor
      progressLabel.stringValue = "正在校验 SHA-256 完整性…"
      skipButton.isHidden = true
      pageButton.isHidden = false
      secondaryButton.isHidden = true
      secondaryCancels = false
      primaryButton.title = "校验中…"
      primaryButton.isEnabled = false
      primaryAction = .download

    case .installing:
      progressBar.isHidden = false
      progressBar.isIndeterminate = true
      progressBar.startAnimation(nil)
      progressLabel.isHidden = false
      progressLabel.textColor = .secondaryLabelColor
      progressLabel.stringValue = "校验通过，正在静默解压并准备更新…"
      skipButton.isHidden = true
      pageButton.isHidden = false
      secondaryButton.isHidden = true
      secondaryCancels = false
      primaryButton.title = "准备中…"
      primaryButton.isEnabled = false
      primaryAction = .download

    case .readyToRelaunch:
      progressBar.stopAnimation(nil)
      progressBar.isIndeterminate = false
      progressBar.doubleValue = 1.0
      progressBar.isHidden = false
      progressLabel.isHidden = false
      progressLabel.textColor = .systemGreen
      progressLabel.stringValue = "新版本已校验并准备就绪，点击「立即重启并更新」自动替换旧版本。"
      skipButton.isHidden = true
      pageButton.isHidden = false
      secondaryButton.isHidden = false
      secondaryButton.title = "稍后"
      secondaryCancels = false
      primaryButton.title = "立即重启并更新"
      primaryButton.isEnabled = true
      primaryAction = .installAndRelaunch

    case .verifiedOpened:
      progressBar.stopAnimation(nil)
      progressBar.isIndeterminate = false
      progressBar.doubleValue = 1.0
      progressBar.isHidden = false
      progressLabel.isHidden = false
      progressLabel.textColor = .systemGreen
      progressLabel.stringValue = "当前目录无自动写入权限，已打开安装包，请手动将「轻写」拖入「应用程序」。"
      skipButton.isHidden = true
      pageButton.isHidden = false
      secondaryButton.isHidden = false
      secondaryButton.title = "关闭"
      secondaryCancels = false
      primaryButton.title = "退出轻写以完成替换"
      primaryButton.isEnabled = true
      primaryAction = .quit

    case .failed(_, let message):
      progressBar.stopAnimation(nil)
      progressBar.isHidden = true
      progressLabel.isHidden = false
      progressLabel.textColor = .systemRed
      progressLabel.stringValue = message
      skipButton.isHidden = true
      pageButton.isHidden = false
      secondaryButton.isHidden = false
      secondaryButton.title = "关闭"
      secondaryCancels = false
      primaryButton.title = "重试"
      primaryButton.isEnabled = true
      primaryAction = .retry
    }
  }

  @objc private func primaryClicked() {
    guard let rel = currentRelease else { return }
    switch primaryAction {
    case .download, .retry:
      onDownload?(rel)
    case .installAndRelaunch:
      onInstallAndRelaunch?()
    case .quit:
      onQuitApp?()
    case .close:
      close()
    }
  }

  @objc private func secondaryClicked() {
    if secondaryCancels {
      onCancel?()
    } else {
      close()
    }
  }

  @objc private func skipClicked() {
    guard let rel = currentRelease else { return }
    onSkip?(rel)
  }

  @objc private func openPageClicked() {
    guard let rel = currentRelease else { return }
    onOpenReleasePage?(rel)
  }
}
