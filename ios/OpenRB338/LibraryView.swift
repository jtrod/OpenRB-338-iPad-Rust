import Observation
import OrbIOS
import OrbLibrary
import SwiftUI
import UniformTypeIdentifiers
import os

extension UTType {
    /// The document types `Info.plist` exports.
    static let rebirthSong = UTType(exportedAs: "local.openrb338.song")
    static let rebirthMod = UTType(exportedAs: "local.openrb338.mod")
}

/// The library of songs and mods: the folders in Documents, what they
/// hold, and opening a file through the panel's own paths. Main thread only.
@Observable
final class LibraryModel {
    let library: Library
    private(set) var songs: [LibraryEntry] = []
    private(set) var mods: [LibraryEntry] = []
    /// What is typed in the sheet's search field; it filters the tab on show and is kept
    /// while the app runs, so the sheet reopens on the same results.
    var query = ""
    /// Whether the library sheet is shown.
    var shown = false

    /// The gate a song passes before it replaces the open one; set
    /// once the song model is made, after the mods folder.
    var song: SongModel?

    private let app: OpaquePointer
    private let log = Logger(subsystem: "local.openrb338.ipad", category: "library")

    init(app: OpaquePointer) {
        self.app = app
        let docs = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
        library = Library(root: docs)
        do {
            try library.prepare()
        } catch {
            log.error("prepare: \(error.localizedDescription, privacy: .public)")
        }
        // a song finds the mod it names in the library's Mods folder
        orb_app_set_mods_dir(app, library.folder(.mod).path)
    }

    /// Reads the two folders again (each time the sheet opens: the Files app may have changed
    /// them).
    func refresh() {
        songs = library.entries(.song)
        mods = library.entries(.mod)
    }

    /// Opens a file of the library: a song in the panel, a mod as the kit. An error (not a
    /// song, not recrypted) shows in the panel's message box. A song replaces the open one
    /// only through the song's gate, which asks first when it has unsaved changes; a mod replaces the kit, not the song, and is not asked
    /// about.
    func open(_ url: URL) {
        switch FileKind(url: url) {
        case .song:
            guard let song else { return openSong(url) }
            song.replace { self.openSong(url) }
            return
        case .mod:
            let start = Date()
            defer { logTime(url, since: start) }
            log.info("open mod \(url.lastPathComponent, privacy: .public)")
            orb_app_open_mod(app, url.path)
        case nil:
            report(ImportError.unsupported(url.lastPathComponent).description)
        }
        shown = false
    }

    private func openSong(_ url: URL) {
        let start = Date()
        defer { logTime(url, since: start) }
        log.info("open song \(url.lastPathComponent, privacy: .public)")
        orb_app_open_song(app, url.path)
        shown = false
    }

    private func logTime(_ url: URL, since start: Date) {
        let ms = Int(Date().timeIntervalSince(start) * 1000)
        log.info("opened \(url.lastPathComponent, privacy: .public) in \(ms) ms")
    }

    /// Copies a file from elsewhere (the picker, another app) into the library and opens the
    /// copy; a song is copied first and asked about before it opens.
    func importAndOpen(_ url: URL) {
        do {
            let copy = try library.importFile(at: url)
            log.info("import \(url.lastPathComponent, privacy: .public) as \(copy.lastPathComponent, privacy: .public)")
            refresh()
            open(copy)
        } catch {
            log.error("import \(url.lastPathComponent, privacy: .public): \(String(describing: error), privacy: .public)")
            shown = false
            report("\(url.lastPathComponent) could not be added to the library: \(error.localizedDescription)")
        }
    }

    /// Shows a message in the panel's message box, which is on screen whether or not the sheet
    /// was (a file sent from another app arrives with the sheet closed).
    private func report(_ message: String) {
        orb_app_report(app, message)
    }
}

/// The button that opens the library, at the top of the left desk margin.
struct LibraryButton: View {
    var model: LibraryModel

    var body: some View {
        Button {
            model.refresh()
            model.shown = true
        } label: {
            VStack(spacing: 2) {
                Image(systemName: "music.note.list")
                    .font(.system(size: 22))
                Text("Library")
                    .font(.system(size: 10))
            }
            .foregroundStyle(.white)
            .frame(minWidth: 44, minHeight: 44)
        }
        .accessibilityIdentifier("library-button")
    }
}

/// The library sheet: the songs or the mods, a tap opens one; Import… brings a
/// file from anywhere the system's picker reaches.
struct LibrarySheet: View {
    @Bindable var model: LibraryModel
    @State private var tab = FileKind.song
    @State private var picking = false

    var body: some View {
        NavigationStack {
            VStack(spacing: 0) {
                Picker("Kind", selection: $tab) {
                    Text("Songs").tag(FileKind.song)
                    Text("Mods").tag(FileKind.mod)
                }
                .pickerStyle(.segmented)
                .padding()
                let entries = tab == .song ? model.songs : model.mods
                let shown = entries.filter { $0.matches(model.query) }
                if entries.isEmpty {
                    EmptyLibrary(kind: tab)
                } else if shown.isEmpty {
                    ContentUnavailableView.search(text: model.query)
                } else {
                    EntryList(entries: shown) { model.open($0.url) }
                }
            }
            .searchable(
                text: $model.query,
                placement: .navigationBarDrawer(displayMode: .always),
                prompt: tab == .song ? "Search songs" : "Search mods"
            )
            .autocorrectionDisabled()
            .textInputAutocapitalization(.never)
            .navigationTitle("Library")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Close") { model.shown = false }
                }
                ToolbarItem(placement: .primaryAction) {
                    Button("Import…") { picking = true }
                        .accessibilityIdentifier("library-import")
                }
            }
            .fileImporter(
                isPresented: $picking, allowedContentTypes: [.rebirthSong, .rebirthMod]
            ) { result in
                if case .success(let url) = result { model.importAndOpen(url) }
            }
        }
    }
}

/// The entries in sections: the top of the folder first, then each subfolder.
struct EntryList: View {
    let entries: [LibraryEntry]
    let open: (LibraryEntry) -> Void

    var body: some View {
        let sections = Dictionary(grouping: entries, by: \.section)
        let order = entries.map(\.section).reduce(into: [String?]()) { seen, s in
            if !seen.contains(s) { seen.append(s) }
        }
        List {
            ForEach(order, id: \.self) { section in
                Section(section ?? "") {
                    ForEach(sections[section] ?? []) { e in
                        Button(e.name) { open(e) }
                            .foregroundStyle(.primary)
                    }
                }
            }
        }
        .listStyle(.insetGrouped)
        .accessibilityIdentifier("library-list")
    }
}

/// What an empty Songs or Mods list says, and how to fill it.
struct EmptyLibrary: View {
    let kind: FileKind

    var body: some View {
        VStack(spacing: 12) {
            Image(systemName: kind == .song ? "music.note" : "square.stack.3d.up")
                .font(.system(size: 40))
                .foregroundStyle(.secondary)
            Text(kind == .song ? "No songs yet" : "No mods yet")
                .font(.title3)
            Text(
                kind == .song
                    ? "Tap Import… to add a song (.rbs), or copy songs into OpenRB-338 › Songs in the Files app or with Finder."
                    : "Tap Import… to add a mod (.rbm), or copy mods into OpenRB-338 › Mods in the Files app or with Finder. Mods must be recrypted on the Mac first (orb mod recrypt)."
            )
            .font(.callout)
            .foregroundStyle(.secondary)
            .multilineTextAlignment(.center)
            .frame(maxWidth: 420)
        }
        .padding()
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .accessibilityIdentifier("library-empty")
    }
}
