import OrbIOS
import SwiftUI

@main
struct OpenRB338App: App {
    @State private var host: AudioHost
    @State private var library: LibraryModel
    @State private var song: SongModel
    @Environment(\.scenePhase) private var scenePhase

    init() {
        let host = AudioHost()
        let library = LibraryModel(app: host.app)
        // after the mods folder is set: a restored song finds its mod
        let song = SongModel(app: host.app, library: library.library)
        library.song = song
        song.onSaved = { library.refresh() }
        host.onTick = { song.refresh() }
        _host = State(initialValue: host)
        _library = State(initialValue: library)
        _song = State(initialValue: song)
    }

    var body: some Scene {
        WindowGroup {
            ContentView(host: host, library: library, song: song)
                // a song or mod sent from another app (AirDrop, "Open in", the Files app):
                // copied into the library and opened
                .onOpenURL { url in library.importAndOpen(url) }
                .task {
                    #if DEBUG
                    // `-autoplay`: Play at launch through the panel's own path, the Link
                    // (simulator checks without a tap)
                    if CommandLine.arguments.contains("-autoplay") { orb_app_play(host.app) }
                    // `-awake`: the screen does not lock while the app is in front (long checks
                    // on the iPad read from screenshots)
                    if CommandLine.arguments.contains("-awake") {
                        UIApplication.shared.isIdleTimerDisabled = true
                    }
                    // the library's script actions: `library` shows the sheet, `close` hides it,
                    // `import:<path>` imports a file as the picker does, `search:<text>` types
                    // in its search field, `pick:<name>` opens the song or mod of that file
                    // name from it
                    host.scriptAction = { action in
                        if action == "library" {
                            library.refresh()
                            library.shown = true
                        } else if action.hasPrefix("search:") {
                            library.query = String(action.dropFirst(7))
                        } else if action.hasPrefix("import:") {
                            library.importAndOpen(URL(fileURLWithPath: String(action.dropFirst(7))))
                        } else if action == "close" {
                            library.shown = false
                        } else if action.hasPrefix("pick:") {
                            let name = String(action.dropFirst(5))
                            library.refresh()
                            guard let e = (library.songs + library.mods)
                                .first(where: { $0.url.lastPathComponent == name })
                            else { return false }
                            library.open(e.url)
                        } else {
                            return false
                        }
                        return true
                    }
                    // the song's script actions: `new`, `save`,
                    // `saveas` (the name prompt), `name:<text>` (types it and presses Save),
                    // `answer:save`, `answer:dontsave`, `answer:cancel` (the question),
                    // `replace` and `cancel` (the Replace question)
                    let libraryAction = host.scriptAction
                    host.scriptAction = { action in
                        switch action {
                        case "new": song.newSong()
                        case "save": song.save()
                        case "saveas": song.saveAs()
                        case let a where a.hasPrefix("name:"):
                            song.nameDraft = String(a.dropFirst(5))
                            song.confirmName()
                        case "answer:save": song.answerSave()
                        case "answer:dontsave": song.answerDontSave()
                        case "answer:cancel", "cancel": song.cancel()
                        case "replace": song.confirmReplace()
                        default: return libraryAction?(action) ?? false
                        }
                        return true
                    }
                    // `-at <seconds> <action>`, repeated: see AudioHost.runScript
                    host.runScript(CommandLine.arguments)
                    #endif
                }
        }
        .onChange(of: scenePhase) { _, phase in
            // the recovery copy, when iPadOS may end the app
            if phase == .background { song.enterBackground() }
        }
        .commands {
            // a hardware keyboard's ⌘N, ⌘S and ⌘⇧S
            CommandGroup(replacing: .newItem) {
                Button("New") { song.newSong() }
                    .keyboardShortcut("n")
            }
            CommandGroup(replacing: .saveItem) {
                Button("Save") { song.save() }
                    .keyboardShortcut("s")
                Button("Save As…") { song.saveAs() }
                    .keyboardShortcut("s", modifiers: [.command, .shift])
            }
        }
    }
}
