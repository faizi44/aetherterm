// Draws the application icon. Run from the repository root on a Mac:
//   swift scripts/make-icon.swift
// Writes assets/icon.png and assets/AetherTerm.icns.
import AppKit

let canvas = 1024.0

func color(_ hex: Int, _ alpha: Double = 1) -> CGColor {
    CGColor(srgbRed: Double(hex >> 16 & 255) / 255, green: Double(hex >> 8 & 255) / 255,
            blue: Double(hex & 255) / 255, alpha: alpha)
}

func gradient(_ stops: [(CGColor, Double)]) -> CGGradient {
    CGGradient(colorsSpace: CGColorSpace(name: CGColorSpace.sRGB),
               colors: stops.map(\.0) as CFArray, locations: stops.map { CGFloat($0.1) })!
}

func draw(_ size: Int) -> CGImage {
    let c = CGContext(data: nil, width: size, height: size, bitsPerComponent: 8, bytesPerRow: 0,
                      space: CGColorSpace(name: CGColorSpace.sRGB)!,
                      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    c.scaleBy(x: Double(size) / canvas, y: Double(size) / canvas)
    c.interpolationQuality = .high

    // The rounded square of Apple's icon grid.
    let tile = CGRect(x: 100, y: 100, width: 824, height: 824)
    let shape = CGPath(roundedRect: tile, cornerWidth: 186, cornerHeight: 186, transform: nil)
    c.saveGState()
    c.setShadow(offset: CGSize(width: 0, height: -10), blur: 24, color: color(0x000000, 0.35))
    c.addPath(shape)
    c.setFillColor(color(0x11141c))
    c.fillPath()
    c.restoreGState()

    c.saveGState()
    c.addPath(shape)
    c.clip()
    c.drawLinearGradient(gradient([(color(0x2a3450), 0), (color(0x151a27), 0.55), (color(0x0c0f16), 1)]),
                         start: CGPoint(x: 360, y: 924), end: CGPoint(x: 640, y: 100),
                         options: [.drawsBeforeStartLocation, .drawsAfterEndLocation])
    // Light from the cursor.
    c.drawRadialGradient(gradient([(color(0x5fd0cf, 0.42), 0), (color(0x5fd0cf, 0), 1)]),
                         startCenter: CGPoint(x: 512, y: 356), startRadius: 0,
                         endCenter: CGPoint(x: 512, y: 356), endRadius: 330, options: [])
    c.restoreGState()

    // The letter: a prompt's chevron turned upwards.
    let letter = CGMutablePath()
    letter.move(to: CGPoint(x: 302, y: 306))
    letter.addLine(to: CGPoint(x: 512, y: 736))
    letter.addLine(to: CGPoint(x: 722, y: 306))
    let outline = letter.copy(strokingWithWidth: 88, lineCap: .round, lineJoin: .round, miterLimit: 10)
    c.saveGState()
    c.addPath(outline)
    c.clip()
    c.drawLinearGradient(gradient([(color(0xffffff), 0), (color(0xc9d4ea), 1)]),
                         start: CGPoint(x: 512, y: 780), end: CGPoint(x: 512, y: 262), options: [])
    c.restoreGState()

    // The cursor, where the crossbar would be.
    let cursor = CGPath(roundedRect: CGRect(x: 462, y: 268, width: 100, height: 176),
                        cornerWidth: 18, cornerHeight: 18, transform: nil)
    c.saveGState()
    c.setShadow(offset: .zero, blur: 46, color: color(0x86e6e4, 0.9))
    c.addPath(cursor)
    c.setFillColor(color(0x86e6e4))
    c.fillPath()
    c.restoreGState()

    // A thin edge keeps the dark tile visible on dark backgrounds.
    c.addPath(CGPath(roundedRect: tile.insetBy(dx: 2, dy: 2), cornerWidth: 184, cornerHeight: 184,
                     transform: nil))
    c.setStrokeColor(color(0xffffff, 0.13))
    c.setLineWidth(4)
    c.strokePath()
    return c.makeImage()!
}

func write(_ size: Int, _ path: String) throws {
    let image = NSBitmapImageRep(cgImage: draw(size))
    try image.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: path))
}

let set = NSTemporaryDirectory() + "AetherTerm.iconset"
try? FileManager.default.removeItem(atPath: set)
try FileManager.default.createDirectory(atPath: set, withIntermediateDirectories: true)
for points in [16, 32, 128, 256, 512] {
    try write(points, "\(set)/icon_\(points)x\(points).png")
    try write(points * 2, "\(set)/icon_\(points)x\(points)@2x.png")
}
try write(256, "assets/icon.png")
let tool = Process()
tool.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
tool.arguments = ["-c", "icns", set, "-o", "assets/AetherTerm.icns"]
try tool.run()
tool.waitUntilExit()
try FileManager.default.removeItem(atPath: set)
exit(tool.terminationStatus)
