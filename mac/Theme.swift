import AppKit

func colorFromRGB(_ rgb: UInt32, alpha: CGFloat = 1.0) -> NSColor {
  NSColor(
    srgbRed: CGFloat((rgb >> 16) & 0xFF) / 255.0,
    green: CGFloat((rgb >> 8) & 0xFF) / 255.0,
    blue: CGFloat(rgb & 0xFF) / 255.0,
    alpha: alpha)
}

struct EditorTheme {
  let background: NSColor
  let foreground: NSColor
  let secondary: NSColor
  let border: NSColor
  let accent: NSColor
  let selectionBg: NSColor
  let searchMatchBg: NSColor
  let searchActiveBg: NSColor
  let inlineCodeBg: NSColor
  let errorUnderline: NSColor
  let placeholder: NSColor
  let styleColors: [NSColor]

  static func current(for appearance: NSAppearance?) -> EditorTheme {
    let dark = (appearance ?? NSApp.effectiveAppearance).bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
    let p = qd_theme_palette(dark)
    let styles: [NSColor] = [
      colorFromRGB(p.styles.0),
      colorFromRGB(p.styles.1),
      colorFromRGB(p.styles.2),
      colorFromRGB(p.styles.3),
      colorFromRGB(p.styles.4),
      colorFromRGB(p.styles.5),
      colorFromRGB(p.styles.6),
      colorFromRGB(p.styles.7),
      colorFromRGB(p.styles.8),
      colorFromRGB(p.styles.9),
      colorFromRGB(p.styles.10),
      colorFromRGB(p.styles.11),
    ]
    return EditorTheme(
      background: colorFromRGB(p.background),
      foreground: colorFromRGB(p.foreground),
      secondary: colorFromRGB(p.secondary),
      border: colorFromRGB(p.border),
      accent: colorFromRGB(p.accent),
      selectionBg: colorFromRGB(p.selection_bg, alpha: 0.85),
      searchMatchBg: colorFromRGB(p.search_match_bg, alpha: 0.85),
      searchActiveBg: colorFromRGB(p.search_active_bg, alpha: 0.92),
      inlineCodeBg: colorFromRGB(p.inline_code_bg),
      errorUnderline: colorFromRGB(p.error_underline),
      placeholder: colorFromRGB(p.placeholder),
      styleColors: styles)
  }
}

struct FontMetricsPair {
  let prose: NSFont
  let proseBold: NSFont
  let mono: NSFont
  let lineHeight: CGFloat
  let ascent: CGFloat

  init(fontSize: CGFloat) {
    self.prose = NSFont.systemFont(ofSize: fontSize, weight: .regular)
    self.proseBold = NSFont.systemFont(ofSize: fontSize, weight: .semibold)
    self.mono = NSFont.monospacedSystemFont(ofSize: max(10, fontSize - 1), weight: .regular)
    let natural = prose.ascender - prose.descender + prose.leading
    self.lineHeight = ceil(natural * 1.38)
    self.ascent = ceil(prose.ascender + (self.lineHeight - (prose.ascender - prose.descender)) * 0.5)
  }
}
