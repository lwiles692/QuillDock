import AppKit
import CoreText

/// Binary Indexed Tree (Fenwick Tree) for O(log N) prefix-sum line heights,
/// supporting height-preserving resize across line insertions/deletions.
final class HeightTree {
  private var tree: [CGFloat]
  private var values: [CGFloat]
  private(set) var count: Int
  var totalHeight: CGFloat { prefixSum(count) }

  init(count: Int, defaultValue: CGFloat) {
    self.count = max(1, count)
    self.values = [CGFloat](repeating: defaultValue, count: self.count)
    self.tree = [CGFloat](repeating: 0, count: self.count + 1)
    rebuildTreeFromValues()
  }

  private func rebuildTreeFromValues() {
    for i in 0...count {
      tree[i] = 0
    }
    for i in 1...count {
      tree[i] += values[i - 1]
      let parent = i + (i & -i)
      if parent <= count {
        tree[parent] += tree[i]
      }
    }
  }

  /// Resizes line count while preserving existing measured heights for `0..<min(old, new)`.
  func resize(to newCount: Int, defaultValue: CGFloat) {
    let target = max(1, newCount)
    if target == count { return }
    if target < count {
      values.removeSubrange(target..<count)
    } else {
      values.append(contentsOf: repeatElement(defaultValue, count: target - count))
    }
    count = target
    if tree.count != count + 1 {
      tree = [CGFloat](repeating: 0, count: count + 1)
    }
    rebuildTreeFromValues()
  }

  func value(at index: Int) -> CGFloat {
    guard index >= 0 && index < count else { return 0 }
    return values[index]
  }

  func set(index: Int, to newValue: CGFloat) {
    guard index >= 0 && index < count else { return }
    let delta = newValue - values[index]
    if abs(delta) < 0.01 { return }
    values[index] = newValue
    var i = index + 1
    while i <= count {
      tree[i] += delta
      i += i & -i
    }
  }

  /// Sum of heights for lines `0..<endExclusive`.
  func prefixSum(_ endExclusive: Int) -> CGFloat {
    var i = min(max(0, endExclusive), count)
    var sum: CGFloat = 0
    while i > 0 {
      sum += tree[i]
      i -= i & -i
    }
    return sum
  }

  /// Finds the logical line index containing vertical coordinate `y`.
  func line(atY y: CGFloat) -> Int {
    if y <= 0 || count <= 1 { return 0 }
    var idx = 0
    var bit = 1
    while (bit << 1) <= count { bit <<= 1 }
    var rem = y
    while bit > 0 {
      let next = idx + bit
      if next <= count && tree[next] <= rem {
        rem -= tree[next]
        idx = next
      }
      bit >>= 1
    }
    return min(idx, count - 1)
  }
}

struct WrappedLine {
  let ctLine: CTLine
  let utf16Start: Int
  let utf16Length: Int
}

struct CachedLineLayout {
  let version: UInt64
  let isMonoLine: Bool
  let wrapped: [WrappedLine]
  let inlineCodeRuns: [QdUtf16Range]
  let errorSquiggleRuns: [QdUtf16Range]
  let utf16Length: Int
  let width: CGFloat
  let height: CGFloat
}

/// Content-versioned per-logical-line CoreText soft-wrap layout cache + Fenwick height tree.
/// Preserves cached `CTLine`s across edits on other lines and even reuses `CTLine`s in O(1)
/// via `versionPool` when lines shift vertically after inserting/deleting newlines!
final class LayoutCache {
  private var cache: [Int: CachedLineLayout] = [:]
  private var versionPool: [UInt64: CachedLineLayout] = [:]
  private(set) var heights: HeightTree
  private var wrapWidth: CGFloat = 600
  private var defaultLineHeight: CGFloat = 24
  private var lineCount: Int = 1
  private let maxPoolEntries = 4096

  init() {
    self.heights = HeightTree(count: 1, defaultValue: 24)
  }

  func reset(lineCount: Int, wrapWidth: CGFloat, defaultLineHeight: CGFloat) {
    let clampedCount = max(1, lineCount)
    self.lineCount = clampedCount
    self.wrapWidth = max(40, wrapWidth)
    self.defaultLineHeight = max(12, defaultLineHeight)
    self.cache.removeAll(keepingCapacity: true)
    self.versionPool.removeAll(keepingCapacity: true)
    self.heights = HeightTree(count: clampedCount, defaultValue: self.defaultLineHeight)
  }

  /// Incrementally syncs line count after text/style edits WITHOUT wiping valid cached `CTLine`s!
  func syncLineCount(_ newLineCount: Int, defaultLineHeight: CGFloat) {
    let clampedCount = max(1, newLineCount)
    if abs(defaultLineHeight - self.defaultLineHeight) > 0.1 {
      reset(lineCount: clampedCount, wrapWidth: wrapWidth, defaultLineHeight: defaultLineHeight)
      return
    }
    if clampedCount != self.lineCount {
      self.lineCount = clampedCount
      self.heights.resize(to: clampedCount, defaultValue: self.defaultLineHeight)
    }
  }

  func invalidateAll(lineCount: Int, defaultLineHeight: CGFloat) {
    reset(lineCount: lineCount, wrapWidth: wrapWidth, defaultLineHeight: defaultLineHeight)
  }

  func updateWrapWidth(_ newWidth: CGFloat) {
    let w = max(40, newWidth)
    if abs(w - wrapWidth) > 0.5 {
      wrapWidth = w
      cache.removeAll(keepingCapacity: true)
      versionPool.removeAll(keepingCapacity: true)
    }
  }

  func totalHeight() -> CGFloat {
    heights.totalHeight
  }

  func lineY(_ index: Int) -> CGFloat {
    heights.prefixSum(index)
  }

  func line(atY y: CGFloat) -> Int {
    heights.line(atY: y)
  }

  /// Fast O(1) lookup by `(lineIndex, version)` with fallback to `versionPool` when lines shift!
  func cachedLayout(lineIndex: Int, version: UInt64) -> CachedLineLayout? {
    guard version != 0 else { return nil }
    if let existing = cache[lineIndex],
      existing.version == version,
      abs(existing.width - wrapWidth) < 0.5
    {
      return existing
    }
    if let pooled = versionPool[version], abs(pooled.width - wrapWidth) < 0.5 {
      cache[lineIndex] = pooled
      heights.set(index: lineIndex, to: pooled.height)
      return pooled
    }
    return nil
  }

  func buildAndStore(
    lineIndex: Int,
    version: UInt64,
    text: String,
    isMonoLine: Bool,
    runs: UnsafeBufferPointer<QdStyleRun>,
    fonts: FontMetricsPair,
    theme: EditorTheme
  ) -> CachedLineLayout {
    if version != 0, let hit = cachedLayout(lineIndex: lineIndex, version: version) {
      return hit
    }

    let utf16Len = text.utf16.count
    let baseFont = isMonoLine ? fonts.mono : fonts.prose
    if utf16Len == 0 {
      let emptyAttr = NSAttributedString(string: "", attributes: [.font: baseFont])
      let ct = CTLineCreateWithAttributedString(emptyAttr)
      let layout = CachedLineLayout(
        version: version,
        isMonoLine: isMonoLine,
        wrapped: [WrappedLine(ctLine: ct, utf16Start: 0, utf16Length: 0)],
        inlineCodeRuns: [],
        errorSquiggleRuns: [],
        utf16Length: 0,
        width: wrapWidth,
        height: fonts.lineHeight)
      store(lineIndex: lineIndex, layout: layout)
      return layout
    }

    let attr = NSMutableAttributedString(
      string: text,
      attributes: [
        .font: baseFont,
        .foregroundColor: theme.foreground,
      ])

    var inlineCodeRuns: [QdUtf16Range] = []
    var errorSquiggleRuns: [QdUtf16Range] = []

    for run in runs {
      let start = Int(run.start_utf16)
      let len = Int(run.len_utf16)
      guard start >= 0 && start + len <= utf16Len && len > 0 else { continue }
      if (run.flags & UInt8(QD_RUN_INLINE_CODE_BG)) != 0 {
        inlineCodeRuns.append(QdUtf16Range(start: run.start_utf16, len: run.len_utf16))
      }
      if (run.flags & UInt8(QD_RUN_ERROR_SQUIGGLE)) != 0 {
        errorSquiggleRuns.append(QdUtf16Range(start: run.start_utf16, len: run.len_utf16))
      }

      let range = NSRange(location: start, length: len)
      let styleIdx = Int(run.style_id)
      if styleIdx > Int(QD_STYLE_TEXT)
        && styleIdx < theme.styleColors.count
        && styleIdx != Int(QD_STYLE_ERROR)
      {
        attr.addAttribute(.foregroundColor, value: theme.styleColors[styleIdx], range: range)
      }
      if run.font_class == UInt8(QD_FONT_MONO) {
        if !isMonoLine {
          attr.addAttribute(.font, value: fonts.mono, range: range)
        }
      } else if (run.flags & UInt8(QD_RUN_BOLD)) != 0 {
        attr.addAttribute(.font, value: fonts.proseBold, range: range)
      }
    }

    let typesetter = CTTypesetterCreateWithAttributedString(attr)
    var wrapped: [WrappedLine] = []
    var cursor = 0
    while cursor < utf16Len {
      var count = CTTypesetterSuggestLineBreak(typesetter, cursor, Double(wrapWidth))
      if count <= 0 {
        count = 1
      }
      if cursor + count < utf16Len {
        let idx = text.utf16.index(text.utf16.startIndex, offsetBy: cursor + count - 1)
        let cu = text.utf16[idx]
        if cu >= 0xD800 && cu <= 0xDBFF && cursor + count + 1 <= utf16Len {
          count += 1
        }
      }
      let ctLine = CTTypesetterCreateLine(typesetter, CFRange(location: cursor, length: count))
      wrapped.append(WrappedLine(ctLine: ctLine, utf16Start: cursor, utf16Length: count))
      cursor += count
    }

    let totalH = CGFloat(max(1, wrapped.count)) * fonts.lineHeight
    let result = CachedLineLayout(
      version: version,
      isMonoLine: isMonoLine,
      wrapped: wrapped,
      inlineCodeRuns: inlineCodeRuns,
      errorSquiggleRuns: errorSquiggleRuns,
      utf16Length: utf16Len,
      width: wrapWidth,
      height: totalH)
    store(lineIndex: lineIndex, layout: result)
    return result
  }

  private func store(lineIndex: Int, layout: CachedLineLayout) {
    cache[lineIndex] = layout
    heights.set(index: lineIndex, to: layout.height)
    if layout.version != 0 {
      if versionPool.count >= maxPoolEntries {
        versionPool.removeAll(keepingCapacity: true)
      }
      versionPool[layout.version] = layout
    }
  }

  func hitTest(
    cached: CachedLineLayout,
    localX: CGFloat,
    localY: CGFloat,
    lineHeight: CGFloat
  ) -> Int {
    guard !cached.wrapped.isEmpty else { return 0 }
    let row = min(max(0, Int(floor(localY / max(1, lineHeight)))), cached.wrapped.count - 1)
    let wline = cached.wrapped[row]
    let rawIdx = CTLineGetStringIndexForPosition(wline.ctLine, CGPoint(x: max(0, localX), y: 0))
    if rawIdx == kCFNotFound {
      return wline.utf16Start
    }
    return min(max(wline.utf16Start, rawIdx), wline.utf16Start + wline.utf16Length)
  }

  /// Returns `(x, rowIndex)` for `utf16Col` within `cached`.
  func position(cached: CachedLineLayout, utf16Col: Int) -> (CGFloat, Int) {
    guard !cached.wrapped.isEmpty else { return (0, 0) }
    let clamped = min(max(0, utf16Col), cached.utf16Length)
    for (row, wline) in cached.wrapped.enumerated() {
      let isLast = row == cached.wrapped.count - 1
      let end = wline.utf16Start + wline.utf16Length
      if clamped < end || (isLast && clamped == end) {
        let offset = CTLineGetOffsetForStringIndex(wline.ctLine, clamped, nil)
        return (offset, row)
      }
    }
    let lastRow = cached.wrapped.count - 1
    let last = cached.wrapped[lastRow]
    let offset = CTLineGetOffsetForStringIndex(last.ctLine, last.utf16Start + last.utf16Length, nil)
    return (offset, lastRow)
  }

  /// Returns horizontal segments for `[startCol, startCol+lenCol)`.
  func rects(
    cached: CachedLineLayout,
    startCol: Int,
    lenCol: Int,
    lineHeight: CGFloat,
    topY: CGFloat,
    originX: CGFloat
  ) -> [NSRect] {
    guard lenCol > 0 else { return [] }
    let selStart = startCol
    let selEnd = startCol + lenCol
    var out: [NSRect] = []
    for (row, wline) in cached.wrapped.enumerated() {
      let ls = wline.utf16Start
      let le = wline.utf16Start + wline.utf16Length
      let a = max(selStart, ls)
      let b = min(selEnd, le)
      if b <= a { continue }
      let x0 = CTLineGetOffsetForStringIndex(wline.ctLine, a, nil)
      let x1 = CTLineGetOffsetForStringIndex(wline.ctLine, b, nil)
      let minX = min(x0, x1)
      let width = max(2, abs(x1 - x0))
      out.append(
        NSRect(
          x: originX + minX, y: topY + CGFloat(row) * lineHeight, width: width, height: lineHeight))
    }
    return out
  }
}
