// Generates the macOS and Windows icons using only AppKit.
import AppKit

let root = URL(fileURLWithPath: FileManager.default.currentDirectoryPath)
let folder = root.appendingPathComponent(".build/QuillDock.iconset")
try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
func render(_ n: Int, windows: Bool) -> Data {
  let b = NSBitmapImageRep(
    bitmapDataPlanes: nil, pixelsWide: n, pixelsHigh: n, bitsPerSample: 8, samplesPerPixel: 4,
    hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
  NSGraphicsContext.saveGraphicsState()
  NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: b)!
  let c = NSGraphicsContext.current!.cgContext
  let scale = CGFloat(n) / 1024
  c.scaleBy(x: scale, y: scale)
  if windows {
    c.translateBy(x: -70, y: -70)
    c.scaleBy(x: 1.137, y: 1.137)
  }
  let shape = NSBezierPath(
    roundedRect: NSRect(x: 99, y: 99, width: 826, height: 826), xRadius: 193, yRadius: 193)
  let base = NSColor(srgbRed: 0.18, green: 0.22, blue: 0.66, alpha: 1)
  base.setFill()
  c.saveGState()
  if !windows {
    c.setShadow(
      offset: CGSize(width: 0, height: -14 * scale), blur: 23 * scale,
      color: NSColor.black.withAlphaComponent(0.32).cgColor)
  }
  shape.fill()
  c.restoreGState()
  NSGradient(starting: NSColor(srgbRed: 0.44, green: 0.49, blue: 1, alpha: 1), ending: base)!.draw(
    in: shape, angle: -77)
  NSColor.white.withAlphaComponent(0.24).setStroke()
  shape.lineWidth = 4
  shape.stroke()
  // A folded nib and a short baseline.
  c.translateBy(x: 530, y: 548)
  c.rotate(by: .pi / 4)
  NSColor.white.setFill()
  NSBezierPath(
    roundedRect: NSRect(x: -146, y: -93, width: 420, height: 186), xRadius: 76, yRadius: 76
  ).fill()
  NSBezierPath(rect: NSRect(x: -153, y: -93, width: 117, height: 186)).fill()
  let nib = NSBezierPath()
  nib.move(to: NSPoint(x: -190, y: 92))
  nib.line(to: NSPoint(x: -190, y: -92))
  nib.line(to: NSPoint(x: -321, y: -16))
  nib.curve(
    to: NSPoint(x: -321, y: 16), controlPoint1: NSPoint(x: -334, y: -9),
    controlPoint2: NSPoint(x: -334, y: 9))
  nib.close()
  nib.fill()
  c.rotate(by: -.pi / 4)
  NSColor(srgbRed: 0.58, green: 0.9, blue: 1, alpha: 1).setFill()
  NSBezierPath(roundedRect: NSRect(x: 1, y: -254, width: 209, height: 61), xRadius: 30, yRadius: 30)
    .fill()
  NSGraphicsContext.restoreGraphicsState()
  return b.representation(using: .png, properties: [:])!
}
for s in [16, 32, 128, 256, 512] {
  for m in [1, 2] {
    let name = "icon_\(s)x\(s)" + (m == 2 ? "@2x" : "") + ".png"
    try render(s * m, windows: false).write(to: folder.appendingPathComponent(name))
  }
}
var ico = Data()
func appendLE<T: FixedWidthInteger>(_ n: T) {
  var v = n.littleEndian
  withUnsafeBytes(of: &v) { ico.append(contentsOf: $0) }
}
let sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
appendLE(UInt16(0))
appendLE(UInt16(1))
appendLE(UInt16(sizes.count))
var body = Data()
for n in sizes {
  let png = render(n, windows: true)
  let byte = UInt8(truncatingIfNeeded: n)
  ico.append(contentsOf: [byte, byte, 0, 0])
  appendLE(UInt16(1))
  appendLE(UInt16(32))
  appendLE(UInt32(png.count))
  appendLE(UInt32(6 + sizes.count * 16 + body.count))
  body.append(png)
}
ico.append(body)
try ico.write(to: root.appendingPathComponent("windows/QuillDock.ico"))
