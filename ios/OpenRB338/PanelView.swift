import OrbIOS
import QuartzCore
import SwiftUI
import UIKit

/// A view whose layer is a CAMetalLayer that the Rust side draws upstream's panel into: Swift owns the view, the layer and the display link; each tick calls
/// `orb_view_frame` with the app.
final class MetalPanelView: UIView {
    override class var layerClass: AnyClass { CAMetalLayer.self }

    private let app: OpaquePointer

    init(app: OpaquePointer) {
        self.app = app
        super.init(frame: .zero)
        // every finger, not only the first (spec, "Several controls can be held
        // at once")
        isMultipleTouchEnabled = true
    }

    required init?(coder: NSCoder) { fatalError("not from a storyboard") }

    private var view: OpaquePointer?
    private var link: CADisplayLink?
    /// Frames drawn, for the debug line.
    private(set) var frames: UInt64 = 0
    /// No frames while the panel is covered (the portrait message) or the app is not active
    /// (iPadOS drops GPU work then). On resuming, the panel's images are loaded again, in case
    /// an upload was dropped.
    var paused = false {
        didSet {
            link?.isPaused = paused
            if oldValue, !paused, let view { orb_view_reload_images(view) }
        }
    }

    deinit {
        link?.invalidate()
        if let view { orb_view_free(view) }
    }

    private var pixels: (UInt32, UInt32, Float) {
        let scale = window?.screen.scale ?? traitCollection.displayScale
        return (
            UInt32((bounds.width * scale).rounded()), UInt32((bounds.height * scale).rounded()),
            Float(scale)
        )
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        let (w, h, scale) = pixels
        guard w > 0, h > 0 else { return }
        contentScaleFactor = CGFloat(scale)
        if let view {
            orb_view_resize(view, w, h, scale)
        } else {
            let layer = Unmanaged.passUnretained(self.layer).toOpaque()
            view = orb_view_new(layer, w, h, scale)
        }
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        link?.invalidate()
        link = nil
        guard window != nil else { return }
        let link = CADisplayLink(target: self, selector: #selector(tick(_:)))
        link.isPaused = paused
        link.add(to: .main, forMode: .common)
        self.link = link
    }

    // MARK: - Touches: each finger's phase, position and id go to the panel

    /// The id of each finger on the view, from its began to its ended or cancelled.
    private var touchIds: [ObjectIdentifier: UInt64] = [:]
    private var nextTouchId: UInt64 = 1

    private func send(_ touches: Set<UITouch>, _ phase: UInt32) {
        for touch in touches {
            let key = ObjectIdentifier(touch)
            let id: UInt64
            if let known = touchIds[key] {
                id = known
            } else {
                id = nextTouchId
                nextTouchId += 1
                touchIds[key] = id
            }
            let p = touch.location(in: self)
            orb_app_touch(app, id, phase, Float(p.x), Float(p.y))
            if phase == UInt32(ORB_TOUCH_ENDED) || phase == UInt32(ORB_TOUCH_CANCELLED) {
                touchIds[key] = nil
            }
        }
    }

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
        send(touches, UInt32(ORB_TOUCH_BEGAN))
    }

    override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent?) {
        send(touches, UInt32(ORB_TOUCH_MOVED))
    }

    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
        send(touches, UInt32(ORB_TOUCH_ENDED))
    }

    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) {
        send(touches, UInt32(ORB_TOUCH_CANCELLED))
    }

    @objc private func tick(_ link: CADisplayLink) {
        guard let view else { return }
        if orb_view_frame(view, app, link.timestamp) { PanelStats.frames += 1 }
        frames = orb_view_frames(view)
    }
}

/// The panel's frames drawn, read by the debug status for its frame rate (main thread).
enum PanelStats {
    static var frames: UInt64 = 0
}

struct PanelView: UIViewRepresentable {
    let app: OpaquePointer
    var paused = false

    func makeUIView(context: Context) -> MetalPanelView { MetalPanelView(app: app) }
    func updateUIView(_ uiView: MetalPanelView, context: Context) {
        if uiView.paused != paused { uiView.paused = paused }
    }
}
