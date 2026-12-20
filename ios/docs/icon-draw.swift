import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

let n = 1024
let cs = CGColorSpace(name: CGColorSpace.sRGB)!
let ctx = CGContext(data: nil, width: n, height: n, bitsPerComponent: 8, bytesPerRow: 0, space: cs,
                    bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)!
func c(_ r: Double, _ g: Double, _ b: Double, _ a: Double = 1) -> CGColor { CGColor(srgbRed: r, green: g, blue: b, alpha: a) }
func grad(_ cols: [CGColor], _ locs: [CGFloat]) -> CGGradient { CGGradient(colorsSpace: cs, colors: cols as CFArray, locations: locs)! }
let W = CGFloat(n)

// Draws ios/OpenRB338/Assets.xcassets/AppIcon.appiconset/icon.png: swift docs/icon-draw.swift OUT.png
// background: deep blue-black with a warm glow from below
ctx.drawLinearGradient(grad([c(0.07,0.07,0.10), c(0.02,0.02,0.03)], [0,1]),
                       start: CGPoint(x: 0, y: W), end: CGPoint(x: 0, y: 0), options: [])
ctx.drawRadialGradient(grad([c(1,0.35,0.05,0.35), c(1,0.35,0.05,0)], [0,1]),
                       startCenter: CGPoint(x: W/2, y: 600), startRadius: 0,
                       endCenter: CGPoint(x: W/2, y: 600), endRadius: 470, options: [])

// knob centre (CG origin is bottom-left)
let k = CGPoint(x: W/2, y: 600)
let start = CGFloat.pi * 1.25, sweep = CGFloat.pi * 1.5   // 7 o'clock to 5 o'clock
let value: CGFloat = 0.78

// tick ring
for i in 0...10 {
    let a = start - sweep * CGFloat(i) / 10
    let lit = CGFloat(i) / 10 <= value
    ctx.setStrokeColor(lit ? c(1,0.62,0.15) : c(0.30,0.30,0.34))
    ctx.setLineWidth(18); ctx.setLineCap(.round)
    ctx.move(to: CGPoint(x: k.x + 330*cos(a), y: k.y + 330*sin(a)))
    ctx.addLine(to: CGPoint(x: k.x + 370*cos(a), y: k.y + 370*sin(a)))
    ctx.strokePath()
}
// glowing value arc
ctx.saveGState()
ctx.setShadow(offset: .zero, blur: 40, color: c(1,0.45,0.05,0.9))
ctx.setStrokeColor(c(1,0.5,0.1)); ctx.setLineWidth(26); ctx.setLineCap(.round)
ctx.addArc(center: k, radius: 290, startAngle: start, endAngle: start - sweep*value, clockwise: true)
ctx.strokePath()
ctx.restoreGState()

// knob body: shadow, skirt, chrome cap
ctx.saveGState()
ctx.setShadow(offset: CGSize(width: 0, height: -24), blur: 50, color: c(0,0,0,0.85))
ctx.setFillColor(c(0.12,0.12,0.14))
ctx.fillEllipse(in: CGRect(x: k.x-240, y: k.y-240, width: 480, height: 480))
ctx.restoreGState()
// knurled skirt
for i in 0..<48 {
    let a = CGFloat(i) / 48 * 2 * .pi
    ctx.setStrokeColor(i % 2 == 0 ? c(0.22,0.22,0.25) : c(0.08,0.08,0.09))
    ctx.setLineWidth(10)
    ctx.move(to: CGPoint(x: k.x + 200*cos(a), y: k.y + 200*sin(a)))
    ctx.addLine(to: CGPoint(x: k.x + 236*cos(a), y: k.y + 236*sin(a)))
    ctx.strokePath()
}
ctx.saveGState()
ctx.addEllipse(in: CGRect(x: k.x-195, y: k.y-195, width: 390, height: 390)); ctx.clip()
ctx.drawLinearGradient(grad([c(0.96,0.96,0.98), c(0.62,0.63,0.67), c(0.30,0.31,0.34)], [0,0.5,1]),
                       start: CGPoint(x: k.x-150, y: k.y+190), end: CGPoint(x: k.x+150, y: k.y-190), options: [])
// brushed rings
for r in stride(from: 20, to: 195, by: 14) {
    ctx.setStrokeColor(c(1,1,1, r % 28 == 0 ? 0.10 : 0.04)); ctx.setLineWidth(3)
    ctx.strokeEllipse(in: CGRect(x: k.x-CGFloat(r), y: k.y-CGFloat(r), width: CGFloat(2*r), height: CGFloat(2*r)))
}
ctx.restoreGState()
// pointer
let pa = start - sweep*value
ctx.setStrokeColor(c(0.10,0.10,0.12)); ctx.setLineWidth(30); ctx.setLineCap(.round)
ctx.move(to: CGPoint(x: k.x + 60*cos(pa), y: k.y + 60*sin(pa)))
ctx.addLine(to: CGPoint(x: k.x + 165*cos(pa), y: k.y + 165*sin(pa)))
ctx.strokePath()

// step row: 8 pads, an acid pattern lit
let lit = [true, false, true, true, false, true, false, true]
let accent = [true, false, false, true, false, false, false, true]
let padW: CGFloat = 86, gap: CGFloat = 22
let x0 = (W - (8*padW + 7*gap)) / 2
for i in 0..<8 {
    let r = CGRect(x: x0 + CGFloat(i)*(padW+gap), y: 120, width: padW, height: 120)
    let p = CGPath(roundedRect: r, cornerWidth: 18, cornerHeight: 18, transform: nil)
    ctx.saveGState()
    if lit[i] {
        let col = accent[i] ? c(1,0.25,0.12) : c(1,0.62,0.15)
        ctx.setShadow(offset: .zero, blur: 34, color: col)
        ctx.setFillColor(col)
    } else {
        ctx.setFillColor(c(0.18,0.18,0.21))
    }
    ctx.addPath(p); ctx.fillPath()
    ctx.restoreGState()
    // glossy top highlight
    ctx.saveGState(); ctx.addPath(p); ctx.clip()
    ctx.drawLinearGradient(grad([c(1,1,1,lit[i] ? 0.45 : 0.12), c(1,1,1,0)], [0,1]),
                           start: CGPoint(x: 0, y: r.maxY), end: CGPoint(x: 0, y: r.midY), options: [])
    ctx.restoreGState()
}

let img = ctx.makeImage()!
let url = URL(fileURLWithPath: CommandLine.arguments[1])
let d = CGImageDestinationCreateWithURL(url as CFURL, UTType.png.identifier as CFString, 1, nil)!
CGImageDestinationAddImage(d, img, nil); CGImageDestinationFinalize(d)
