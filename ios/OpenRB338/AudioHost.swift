import AVFAudio
import Observation
import OrbIOS
import UIKit
import os

/// The app's audio: the session, an AVAudioEngine whose source node calls the Rust
/// render function, and the main thread's side of the player.
///
/// The output runs while the app is in the foreground, since the panel's own Play and its
/// controls need it at any moment. In the background it keeps running only while a song plays:
/// it is released at once when the app leaves stopped, and a moment after a song stops there
/// (spec, "Playback continues in the background").
@Observable
final class AudioHost {
    /// What the debug line shows.
    private(set) var status = "stopped"

    /// The panel app (upstream's `App` with its player link), shared with the panel view.
    let app: OpaquePointer
    private var audio: OpaquePointer?
    private let engine = AVAudioEngine()
    private var source: AVAudioSourceNode?
    private var sampleRate: Double = 0
    /// The main thread's tick. A timer, not a display link: it keeps firing in the background
    /// while the audio session is active, so a song that stops there is still noticed.
    private var timer: DispatchSourceTimer?
    private var playing = false
    private var inBackground = false
    /// When the song was first seen stopped while the output runs.
    private var stoppedSince: Date?
    /// No new start of the output before this (after a refusal, or while the system holds
    /// the session for a call).
    private var retryAt = Date.distantPast
    /// Ticks since the last debug log line.
    private var ticksSinceLog = 0
    /// The panel's frame rate, measured over a second ([`PanelStats`]).
    private var fps = 0
    private var fpsFrom = (frames: UInt64(0), at: Date())
    /// Called at the end of every tick (the song's state for the Song menu).
    var onTick: (() -> Void)?
    #if DEBUG
    /// Script actions handled elsewhere (the library's); returns whether it handled one.
    var scriptAction: ((String) -> Bool)?
    #endif
    private let log = Logger(subsystem: "local.openrb338.ipad", category: "audio")

    init() {
        app = orb_app_new()
        let center = NotificationCenter.default
        if #available(iOS 27, *) {
            center.addObserver(
                self, selector: #selector(sessionInactive(_:)),
                name: AVAudioSession.didBecomeInactiveNotification, object: nil)
        } else {
            center.addObserver(
                self, selector: #selector(interrupted(_:)),
                name: AVAudioSession.interruptionNotification, object: nil)
        }
        center.addObserver(
            self, selector: #selector(routeChanged(_:)),
            name: AVAudioSession.routeChangeNotification, object: nil)
        center.addObserver(
            self, selector: #selector(configurationChanged(_:)),
            name: .AVAudioEngineConfigurationChange, object: engine)
        center.addObserver(
            self, selector: #selector(enteredBackground(_:)),
            name: UIApplication.didEnterBackgroundNotification, object: nil)
        center.addObserver(
            self, selector: #selector(enteringForeground(_:)),
            name: UIApplication.willEnterForegroundNotification, object: nil)
        let timer = DispatchSource.makeTimerSource(queue: .main)
        timer.schedule(deadline: .now(), repeating: .milliseconds(100))
        timer.setEventHandler { [weak self] in self?.tick() }
        timer.resume()
        self.timer = timer
        _ = startOutput()
    }

    deinit {
        timer?.cancel()
        engine.stop()
        if let audio { orb_audio_free(audio) }
        orb_app_free(app)
    }

    // MARK: - Output

    /// Activates the session and starts the engine; `false` when the system refuses.
    private func startOutput() -> Bool {
        if engine.isRunning { return true }
        let session = AVAudioSession.sharedInstance()
        do {
            try session.setCategory(.playback, mode: .default)
            try session.setPreferredSampleRate(44_100)
            try session.setPreferredIOBufferDuration(256.0 / 44_100.0)
            try session.setActive(true)
        } catch {
            log.error("session: \(error.localizedDescription)")
            status = "audio session refused: \(error.localizedDescription)"
            retryAt = Date().addingTimeInterval(1)
            return false
        }
        if source == nil { makeSource(rate: session.sampleRate) }
        do {
            try engine.start()
        } catch {
            log.error("engine: \(error.localizedDescription)")
            status = "audio output refused: \(error.localizedDescription)"
            retryAt = Date().addingTimeInterval(1)
            return false
        }
        stoppedSince = nil
        log.info("output started")
        return true
    }

    /// The source node, made once at the session's rate when the output first starts. If the
    /// hardware rate changes later, the engine converts from this rate.
    private func makeSource(rate: Double) {
        guard let audio = orb_app_take_audio(app, UInt32(rate.rounded())) else { return }
        self.audio = audio
        sampleRate = rate
        let format = AVAudioFormat(standardFormatWithSampleRate: rate, channels: 2)!
        let node = AVAudioSourceNode(format: format) { _, _, frames, list -> OSStatus in
            let buffers = UnsafeMutableAudioBufferListPointer(list)
            guard buffers.count >= 2,
                let left = buffers[0].mData?.assumingMemoryBound(to: Float.self),
                let right = buffers[1].mData?.assumingMemoryBound(to: Float.self)
            else { return kAudioUnitErr_InvalidParameter }
            orb_audio_render(audio, left, right, frames)
            return noErr
        }
        engine.attach(node)
        engine.connect(node, to: engine.mainMixerNode, format: format)
        source = node
    }

    /// Stops the engine and lets the session go, so the app no longer holds the output.
    private func stopOutput() {
        stoppedSince = nil
        guard engine.isRunning else { return }
        engine.stop()
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
        log.info("output stopped")
    }

    // MARK: - The tick

    private func tick() {
        playing = orb_app_tick(app)
        // the output is wanted in the foreground, and in the background while a song plays;
        // after an interruption or a configuration change it comes back by itself
        if (!inBackground || playing) && !engine.isRunning && Date() >= retryAt {
            _ = startOutput()
        }
        if inBackground && engine.isRunning && !playing {
            // keep the output a moment after Stop, so the stop itself is rendered
            let since = stoppedSince ?? Date()
            stoppedSince = since
            if Date().timeIntervalSince(since) > 1.0 { stopOutput() }
        } else {
            stoppedSince = nil
        }
        let elapsed = Date().timeIntervalSince(fpsFrom.at)
        if elapsed >= 1 {
            fps = Int((Double(PanelStats.frames - fpsFrom.frames) / elapsed).rounded())
            fpsFrom = (PanelStats.frames, Date())
        }
        let output = engine.isRunning ? "output on, \(Int(sampleRate)) Hz" : "output off"
        let text = "\(playing ? "playing" : "stopped"), \(output), "
            + "overruns \(orb_app_overruns(app)), resampler errors \(orb_app_output_errors(app)), "
            + "panel \(fps) fps"
        if text != status { status = text }
        onTick?()
        #if DEBUG
        // every 2 s, with the rendered time, for checks that cannot listen (the background)
        ticksSinceLog += 1
        if ticksSinceLog >= 20 {
            ticksSinceLog = 0
            let rendered = Double(orb_app_frames(app)) / 44_100
            log.info(
                "\(text, privacy: .public), rendered \(rendered, format: .fixed(precision: 1)) s"
            )
        }
        #endif
    }

    // MARK: - Background, interruptions and routes

    @objc private func enteredBackground(_ note: Notification) {
        inBackground = true
        if !orb_app_tick(app) { stopOutput() }
    }

    @objc private func enteringForeground(_ note: Notification) {
        inBackground = false
        _ = startOutput()
    }

    /// The system made the session inactive (a call, Siri, another app's audio) and stopped
    /// the engine. The song is shown stopped and Play starts it again; nothing resumes by
    /// itself. A deactivation the app asked for itself (`stopOutput`) is ignored.
    @available(iOS 27, *)
    @objc private func sessionInactive(_ note: Notification) {
        let context =
            note.userInfo?[AVAudioSession.deactivationContextKey]
            as? AVAudioSession.DeactivationContext
        if context?.source == .app { return }
        DispatchQueue.main.async { self.systemDeactivated() }
    }

    /// Before iPadOS 27: the system's interruption (a call, Siri) began. Its end needs nothing:
    /// the tick starts the output again once the system allows it.
    @objc private func interrupted(_ note: Notification) {
        guard let raw = note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt,
            AVAudioSession.InterruptionType(rawValue: raw) == .began
        else { return }
        DispatchQueue.main.async { self.systemDeactivated() }
    }

    /// What a deactivation by the system leaves: the engine stopped and the song stopped. The
    /// tick starts the output again once the system lets it (the Stop is rendered then, and
    /// the panel shows the song stopped).
    private func systemDeactivated() {
        log.info("session made inactive by the system")
        orb_app_stop(app)
        engine.stop()
        stoppedSince = nil
        retryAt = Date().addingTimeInterval(1)
    }

    @objc private func routeChanged(_ note: Notification) {
        guard let raw = note.userInfo?[AVAudioSessionRouteChangeReasonKey] as? UInt,
            let reason = AVAudioSession.RouteChangeReason(rawValue: raw)
        else { return }
        if reason == .oldDeviceUnavailable {
            DispatchQueue.main.async { self.outputDeviceGone() }
        }
    }

    /// Headphones unplugged: stop rather than blast the speaker (Apple's convention).
    private func outputDeviceGone() {
        log.info("output device gone")
        orb_app_stop(app)
    }

    @objc private func configurationChanged(_ note: Notification) {
        // the engine stopped itself for a new route or rate: the next tick starts it again
        log.info("engine configuration changed")
        DispatchQueue.main.async { self.retryAt = .distantPast }
    }

    #if DEBUG
    // MARK: - Simulator checks

    /// The steps of a `-at <seconds> <action>` launch argument, run through the same paths as
    /// the panel and the system notifications: `play` and `stop` (the panel's transport),
    /// `interrupt` (the system made the session inactive), `route` (the output device went
    /// away and the engine stopped for the new route), `tap:<x>,<y>` (a finger down and up at
    /// view points), `drag:<x>,<y>,<dy>` (a finger down at x,y, moved by dy points and up: on
    /// a knob, a change to the song), `open:<file>` (a song in Documents).
    func runScript(_ arguments: [String]) {
        var i = 0
        while i + 2 < arguments.count {
            guard arguments[i] == "-at", let seconds = Double(arguments[i + 1]) else {
                i += 1
                continue
            }
            let action = arguments[i + 2]
            DispatchQueue.main.asyncAfter(deadline: .now() + seconds) { self.run(action) }
            i += 3
        }
    }

    private func run(_ action: String) {
        log.info("script: \(action, privacy: .public)")
        switch action {
        case "play": orb_app_play(app)
        case "stop": orb_app_stop(app)
        case "interrupt": systemDeactivated()
        case "route":
            outputDeviceGone()
            engine.stop()
            retryAt = .distantPast
        case let a where a.hasPrefix("tap:"):
            // a finger down and up at x,y view points, through the panel's touch interface
            let xy = a.dropFirst(4).split(separator: ",").compactMap { Float($0) }
            guard xy.count == 2 else { break }
            orb_app_touch(app, 1_000_000, UInt32(ORB_TOUCH_BEGAN), xy[0], xy[1])
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) {
                orb_app_touch(self.app, 1_000_000, UInt32(ORB_TOUCH_ENDED), xy[0], xy[1])
            }
        case let a where a.hasPrefix("drag:"):
            let v = a.dropFirst(5).split(separator: ",").compactMap { Float($0) }
            guard v.count == 3 else { break }
            let id: UInt64 = 1_000_001
            orb_app_touch(app, id, UInt32(ORB_TOUCH_BEGAN), v[0], v[1])
            for k in 1...4 {
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.05 * Double(k)) {
                    let y = v[1] + v[2] * Float(k) / 4
                    orb_app_touch(self.app, id, UInt32(ORB_TOUCH_MOVED), v[0], y)
                }
            }
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) {
                orb_app_touch(self.app, id, UInt32(ORB_TOUCH_ENDED), v[0], v[1] + v[2])
            }
        case let a where a.hasPrefix("open:"):
            let docs = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
            let url = docs.appendingPathComponent(String(a.dropFirst(5)))
            orb_app_open_song(app, url.path)
        default:
            if scriptAction?(action) != true {
                log.error("script: unknown action \(action, privacy: .public)")
            }
        }
    }
    #endif
}
