import AppKit

// Coordinates in Finder points, shared with the icon positions in dmg-settings.py.
let size = NSSize(width: 720, height: 480)
let ink = NSColor(srgbRed: 0.13, green: 0.08, blue: 0.12, alpha: 1)
let rose = NSColor(srgbRed: 0.64, green: 0.08, blue: 0.27, alpha: 1)

func label(_ text: String, _ x: CGFloat, _ y: CGFloat, _ points: CGFloat,
           _ weight: NSFont.Weight = .regular, _ color: NSColor = ink) {
    let style: [NSAttributedString.Key: Any] = [
        .font: NSFont.systemFont(ofSize: points, weight: weight), .foregroundColor: color
    ]
    precondition(x + text.size(withAttributes: style).width < 712, text)
    text.draw(at: NSPoint(x: x, y: y), withAttributes: style)
}

func draw() {
    NSColor.white.setFill()
    NSRect(origin: .zero, size: size).fill()
    rose.setStroke()
    let arrow = NSBezierPath()
    arrow.lineCapStyle = .round
    arrow.lineJoinStyle = .round
    arrow.lineWidth = 6
    arrow.move(to: NSPoint(x: 277, y: 76))
    arrow.line(to: NSPoint(x: 443, y: 76))
    arrow.move(to: NSPoint(x: 419, y: 52))
    arrow.line(to: NSPoint(x: 443, y: 76))
    arrow.line(to: NSPoint(x: 419, y: 100))
    arrow.stroke()
    NSColor(srgbRed: 1, green: 0.95, blue: 0.96, alpha: 1).setFill()
    NSRect(x: 0, y: 168, width: 720, height: 312).fill()
    let rows = [
        ("FR", "Glissez Tanda Libre dans Applications, puis ouvrez-la depuis ce dossier.",
         "Si macOS ne peut pas vérifier l’app, vérifiez d’abord sa provenance.",
         "Réglages Système › Confidentialité et sécurité › Ouvrir quand même"),
        ("EN", "Drag Tanda Libre into Applications, then open it from that folder.",
         "If macOS can’t verify the app, check where you downloaded it first.",
         "System Settings › Privacy & Security › Open Anyway"),
        ("ES", "Arrastra Tanda Libre a Aplicaciones y ábrela desde esa carpeta.",
         "Si macOS no puede verificar la app, comprueba primero su origen.",
         "Ajustes del Sistema › Privacidad y seguridad › Abrir igualmente")
    ]
    for (i, row) in rows.enumerated() {
        let y = CGFloat(185 + i * 86)
        label(row.0, 27, y, 16, .bold, rose)
        label(row.1, 68, y, 16, .semibold)
        label(row.2, 68, y + 23, 15)
        label(row.3, 68, y + 45, 15, .medium, rose)
    }
    label("Guide  /  Help  /  Ayuda      tandaslibre.netlify.app/mac/", 68, 447, 15, .bold)
}

for scale in [1, 2] {
    let bitmap = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 720 * scale,
        pixelsHigh: 480 * scale, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true,
        isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    bitmap.size = size
    let context = NSGraphicsContext(bitmapImageRep: bitmap)!
    NSGraphicsContext.current = NSGraphicsContext(cgContext: context.cgContext, flipped: true)
    context.cgContext.translateBy(x: 0, y: size.height)
    context.cgContext.scaleBy(x: 1, y: -1)
    draw()
    let name = scale == 1 ? "install.png" : "install@2x.png"
    try bitmap.representation(using: .png, properties: [:])!.write(
        to: URL(fileURLWithPath: CommandLine.arguments[1]).appendingPathComponent(name))
}
