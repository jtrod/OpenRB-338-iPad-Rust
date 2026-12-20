import SwiftUI

/// The panel, whole and fitted to the window by upstream's own fit, or the
/// "turn to landscape" message while the window is taller than wide. The panel stays in place
/// under the message (its drawing paused), so the song and the panel keep their state. The
/// panel's own transport drives playback; a Debug build shows the audio status in the margin.
struct ContentView: View {
    var host: AudioHost
    @Bindable var library: LibraryModel
    var song: SongModel
    @Environment(\.scenePhase) private var phase

    var body: some View {
        GeometryReader { geo in
            let portrait = geo.size.height > geo.size.width
            ZStack(alignment: .bottomLeading) {
                PanelView(app: host.app, paused: portrait || phase != .active)
                if portrait {
                    TurnToLandscape()
                } else {
                    VStack(spacing: 16) {
                        LibraryButton(model: library)
                        SongMenu(model: song)
                    }
                    .frame(width: margin(geo.size))
                    .frame(maxHeight: .infinity, alignment: .top)
                    .padding(.top, 12)
                    #if DEBUG
                    DebugStatus(status: host.status, width: margin(geo.size))
                    #endif
                }
            }
        }
        .ignoresSafeArea()
        .sheet(isPresented: $library.shown) {
            LibrarySheet(model: library)
                .modifier(SongPrompts(model: song, active: library.shown))
        }
        .modifier(SongPrompts(model: song, active: !library.shown))
        .statusBarHidden()
        .persistentSystemOverlays(.hidden)
    }

    /// The width left at each side of the fitted panel (orb-ui's `PANEL_W` by `PANEL_H`,
    /// 624 by 510 units).
    private func margin(_ size: CGSize) -> CGFloat {
        max(0, (size.width - size.height * 624 / 510) / 2)
    }
}

#if DEBUG
/// The audio status , one item a line, in the desk margin left of the
/// panel so it covers no control.
struct DebugStatus: View {
    let status: String
    let width: CGFloat

    var body: some View {
        Text(status.replacingOccurrences(of: ", ", with: "\n"))
            .font(.system(size: 9, design: .monospaced))
            .foregroundStyle(.white)
            .frame(width: width, alignment: .leading)
            .padding(.bottom, 12)
            .padding(.leading, 4)
            .accessibilityIdentifier("status")
            .allowsHitTesting(false)
    }
}
#endif

/// Shown instead of the panel in a portrait window (spec, "A portrait window").
struct TurnToLandscape: View {
    var body: some View {
        ZStack {
            Color.black
            VStack(spacing: 16) {
                Image(systemName: "rectangle.landscape.rotate")
                    .font(.system(size: 64))
                Text("Turn the iPad to landscape")
                    .font(.title2)
                Text("The panel is shown only in a landscape window.")
                    .font(.body)
                    .foregroundStyle(.secondary)
            }
            .foregroundStyle(.white)
            .multilineTextAlignment(.center)
            .padding()
        }
        .accessibilityIdentifier("turn-to-landscape")
    }
}
