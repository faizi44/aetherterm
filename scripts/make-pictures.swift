// Puts window frames around the self-test's pictures and draws the banner.
// Run by scripts/make-pictures.sh:  swift make-pictures.swift FOLDER
import AppKit

func color(_ hex: Int, _ alpha: Double = 1) -> NSColor {
    NSColor(srgbRed: Double(hex >> 16 & 255) / 255, green: Double(hex >> 8 & 255) / 255,
            blue: Double(hex & 255) / 255, alpha: alpha)
}

for style in ["Regular", "Bold"] {
    let file = URL(fileURLWithPath: "crates/aether-render/fonts/JetBrainsMono-\(style).ttf")
    CTFontManagerRegisterFontsForURL(file as CFURL, .process, nil)
}

func font(_ size: Double, bold: Bool = false) -> NSFont {
    NSFont(name: bold ? "JetBrainsMono-Bold" : "JetBrainsMono-Regular", size: size)!
}

func write(_ width: Int, _ height: Int, _ path: String, _ draw: () -> Void) {
    let image = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: width, pixelsHigh: height,
                                 bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                                 colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: image)
    NSGraphicsContext.current!.imageInterpolation = .high
    draw()
    try! image.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: path))
    print("\(path)  \(width) × \(height)")
}

func text(_ string: String, _ font: NSFont, _ color: NSColor, at point: NSPoint) -> Double {
    let drawn = NSAttributedString(string: string, attributes: [.font: font, .foregroundColor: color])
    drawn.draw(at: point)
    return drawn.size().width
}

func shadow(_ blur: Double, _ color: NSColor, down: Double = 0) {
    let shadow = NSShadow()
    (shadow.shadowBlurRadius, shadow.shadowColor) = (blur, color)
    shadow.shadowOffset = NSSize(width: 0, height: -down)
    shadow.set()
}

/// A picture of the window's contents, framed like a macOS window.
func frame(_ source: String, title: String, to path: String) {
    let contents = NSBitmapImageRep(data: try! Data(contentsOf: URL(fileURLWithPath: source)))!
    let (w, h) = (Double(contents.pixelsWide), Double(contents.pixelsHigh))
    let (bar, margin) = (56.0, 70.0)
    write(Int(w + 2 * margin), Int(h + bar + 2 * margin), path) {
        let window = NSRect(x: margin, y: margin, width: w, height: h + bar)
        let shape = NSBezierPath(roundedRect: window, xRadius: 22, yRadius: 22)
        NSGraphicsContext.saveGraphicsState()
        shadow(50, color(0x000000, 0.45), down: 22)
        color(0x1b1f2a).setFill()
        shape.fill()
        NSGraphicsContext.restoreGraphicsState()
        NSGraphicsContext.saveGraphicsState()
        shape.addClip()
        contents.draw(in: NSRect(x: margin, y: margin, width: w, height: h))
        NSGraphicsContext.restoreGraphicsState()
        for (i, hex) in [0xff5f57, 0xfebc2e, 0x28c840].enumerated() {
            color(hex).setFill()
            let x = margin + 18 + Double(i) * 40
            NSBezierPath(ovalIn: NSRect(x: x, y: margin + h + 16, width: 24, height: 24)).fill()
        }
        let label = font(24, bold: true)
        let width = NSAttributedString(string: title, attributes: [.font: label]).size().width
        _ = text(title, label, color(0x9aa3b5), at: NSPoint(x: margin + (w - width) / 2, y: margin + h + 12))
        color(0xffffff, 0.12).setStroke()
        shape.lineWidth = 2
        shape.stroke()
    }
}

func banner() {
    let (w, h, scale) = (2400.0, 840.0, 2.0 / 3)
    write(Int(w * scale), Int(h * scale), "assets/banner.png") {
        NSGraphicsContext.current!.cgContext.scaleBy(x: scale, y: scale)
        let all = NSRect(x: 0, y: 0, width: w, height: h)
        NSBezierPath(roundedRect: all, xRadius: 48, yRadius: 48).addClip()
        NSGradient(colors: [color(0x2a3450), color(0x141926), color(0x0b0e15)])!.draw(in: all, angle: -60)
        NSGradient(colors: [color(0x5fd0cf, 0.30), color(0x5fd0cf, 0)])!
            .draw(fromCenter: NSPoint(x: 420, y: 330), radius: 0, toCenter: NSPoint(x: 420, y: 330),
                  radius: 620, options: [])
        let icon = NSImage(contentsOfFile: "assets/AetherTerm.icns")!
        icon.draw(in: NSRect(x: 110, y: 160, width: 520, height: 520))

        let left = 720.0
        let name = text("AetherTerm", font(190, bold: true), color(0xf4f7ff), at: NSPoint(x: left, y: 410))
        NSGraphicsContext.saveGraphicsState()
        shadow(50, color(0x86e6e4, 0.9))
        color(0x86e6e4).setFill()
        NSBezierPath(roundedRect: NSRect(x: left + name + 26, y: 462, width: 84, height: 156),
                     xRadius: 14, yRadius: 14).fill()
        NSGraphicsContext.restoreGraphicsState()
        _ = text("A fast terminal that leaves your memory alone.", font(50), color(0xb9c4da),
                 at: NSPoint(x: left + 8, y: 330))

        var x = left + 8
        for (value, what) in [("from 23 MB", "one window"), ("≈ 50 MB", "20 full tabs"), ("0 %", "CPU when idle")] {
            let big = font(54, bold: true), small = font(32)
            let width = max(NSAttributedString(string: value, attributes: [.font: big]).size().width,
                            NSAttributedString(string: what, attributes: [.font: small]).size().width) + 72
            let box = NSBezierPath(roundedRect: NSRect(x: x, y: 130, width: width, height: 152),
                                   xRadius: 26, yRadius: 26)
            color(0xffffff, 0.06).setFill()
            box.fill()
            color(0x86e6e4, 0.35).setStroke()
            box.lineWidth = 2
            box.stroke()
            _ = text(value, big, color(0x86e6e4), at: NSPoint(x: x + 36, y: 192))
            _ = text(what, small, color(0xb9c4da), at: NSPoint(x: x + 36, y: 148))
            x += width + 32
        }
    }
}

let folder = CommandLine.arguments[1]
let pictures = try! FileManager.default.contentsOfDirectory(atPath: folder).filter { $0.hasSuffix(".png") }.sorted()
for (file, (name, title)) in zip(pictures, [("splits", "orbit"), ("search", "orbit"), ("themes", "server")]) {
    frame("\(folder)/\(file)", title: title, to: "assets/screenshot-\(name).png")
}
banner()
